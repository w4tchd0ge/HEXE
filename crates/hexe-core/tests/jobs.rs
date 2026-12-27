//! Jobs manager (S4) integration tests: real child processes, but only
//! `sh`, `sleep`, `cat` and `printf` — never a real security tool, never
//! the network. Fake tools are `sh -c` scripts (no freshly written
//! executables, so no ETXTBSY races).
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)] // test code: failures should be loud

#[path = "../src/test_clock.rs"]
mod test_clock;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use hexe_core::assets::{AssetOptions, AssetStore};
use hexe_core::jobs::{
    JobError, JobEvent, JobId, JobManager, JobMeta, JobRequest, JobScope, JobState, JobSummary,
    JobsConfig, Redaction, ScopeOverride, StoredSpec, Stream, OUTPUT_FILE,
};
use hexe_core::tools::{
    CommandSpec, Decision, Discovery, DiscoveryKind, GenericTool, GenericToolConfig, Nmap,
    OutputFormat, OutputSource, ToolEvent, ToolRunner, MAX_LINE_RESULTS,
};
use tokio::sync::broadcast;

const LIMIT: Duration = Duration::from_secs(30);

fn sh(script: &str) -> CommandSpec {
    CommandSpec::new("sh").arg("-c").arg(script)
}

fn request(spec: CommandSpec, hosts: &[&str]) -> JobRequest {
    let hosts: Vec<String> = hosts.iter().map(|h| (*h).to_owned()).collect();
    let target = hosts.first().cloned().unwrap_or_default();
    JobRequest::new(
        spec,
        JobMeta::new("test", "fake tool", target, hosts, JobScope::allowed()),
    )
}

/// A fresh directory under the build's temp dir (never /tmp in CI here).
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "hexe-jobs-{name}-{}-{:?}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

async fn finished(m: &JobManager, id: JobId) -> JobSummary {
    let start = Instant::now();
    loop {
        let rows = m.list(10_000).await.unwrap();
        if let Some(s) = rows.into_iter().find(|s| s.id == id) {
            if s.state.is_finished() {
                return s;
            }
        }
        assert!(start.elapsed() < LIMIT, "job {id} did not finish");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Lines of job `id` as they stream.
async fn first_line(events: &mut broadcast::Receiver<JobEvent>, id: JobId) -> String {
    let wait = async {
        loop {
            match events.recv().await {
                Ok(JobEvent::Output { id: j, lines }) if j == id => {
                    if let Some(l) = lines.into_iter().find(|l| l.stream == Stream::Stdout) {
                        return l.text;
                    }
                }
                Ok(_) => {}
                Err(e) => panic!("events: {e}"),
            }
        }
    };
    tokio::time::timeout(LIMIT, wait).await.expect("no output")
}

fn alive(pid: &str) -> bool {
    std::process::Command::new("kill")
        .args(["-0", pid])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Whether `pid` is gone, polled for up to a minute: what must have been
/// killed has to sleep longer than that, or it ends in time by itself.
async fn gone(pid: &str) -> bool {
    for _ in 0..test_clock::polls(20) {
        if !alive(pid) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    false
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn limits_hold_under_50_queued_jobs() {
    let m = JobManager::open(
        JobsConfig {
            max_concurrent: 4,
            per_host_concurrent: 1,
            ..JobsConfig::default()
        },
        None,
    )
    .await;
    let mut events = m.subscribe();
    let hosts = ["h0.test", "h1.test", "h2.test", "h3.test", "h4.test"];
    let mut ids = Vec::new();
    for i in 0..50 {
        let host = hosts[i % hosts.len()];
        ids.push(
            m.submit(request(sh("sleep 0.05; echo done"), &[host]))
                .await
                .unwrap(),
        );
    }
    let host_of: HashMap<JobId, &str> = ids
        .iter()
        .enumerate()
        .map(|(i, id)| (*id, hosts[i % hosts.len()]))
        .collect();
    let mut running: HashMap<JobId, &str> = HashMap::new();
    let (mut max_total, mut max_host) = (0, 0);
    let mut done = 0;
    let watch = async {
        while done < 50 {
            let Ok(JobEvent::Changed(s)) = events.recv().await else {
                continue;
            };
            if s.state == JobState::Running && s.started.is_some() {
                running.insert(s.id, host_of[&s.id]);
            } else if s.state.is_finished() {
                assert_eq!(s.state, JobState::Done, "{s:?}");
                running.remove(&s.id);
                done += 1;
            }
            max_total = max_total.max(running.len());
            for h in hosts {
                max_host = max_host.max(running.values().filter(|v| **v == h).count());
            }
        }
    };
    tokio::time::timeout(LIMIT, watch)
        .await
        .expect("jobs stalled");
    assert!(max_total <= 4, "{max_total} jobs ran at once");
    assert_eq!(max_host, 1, "per-host limit");
    assert!(max_total >= 2, "jobs on different hosts ran side by side");
    assert_eq!(m.active(), 0);
}

#[tokio::test]
async fn per_host_interval_spaces_starts() {
    let interval = Duration::from_millis(300);
    let m = JobManager::open(
        JobsConfig {
            max_concurrent: 4,
            per_host_concurrent: 4,
            per_host_min_interval: interval,
            ..JobsConfig::default()
        },
        None,
    )
    .await;
    let before = std::time::SystemTime::now();
    let mut ids = Vec::new();
    for _ in 0..3 {
        ids.push(m.submit(request(sh("true"), &["one.test"])).await.unwrap());
    }
    // Spacing is enforced when a job is dispatched, but `started` is
    // stamped after its temp dir and fork/exec: a job held up there comes
    // closer to the next one, so the gap of a pair says nothing. What no
    // delay can undo: job `k` starts at least `k` intervals after the
    // first submit.
    for (k, id) in (0u32..).zip(ids) {
        let started = finished(&m, id).await.started.unwrap();
        let after = started.duration_since(before).unwrap();
        assert!(after >= interval * k, "job {k} started after {after:?}");
    }
}

#[tokio::test]
async fn cancel_kills_the_whole_process_group() {
    let m = JobManager::open(
        JobsConfig {
            kill_grace: Duration::from_millis(300),
            ..JobsConfig::default()
        },
        None,
    )
    .await;
    let mut events = m.subscribe();
    // The leader starts a grandchild, prints both pids and waits.
    let id = m
        .submit(request(
            sh("sleep 120 & echo \"$$ $!\"; wait"),
            &["10.0.0.1"],
        ))
        .await
        .unwrap();
    let pids = first_line(&mut events, id).await;
    let (leader, grandchild) = pids.split_once(' ').unwrap();
    assert!(alive(leader) && alive(grandchild));
    assert!(m.cancel(id).unwrap());
    let s = finished(&m, id).await;
    assert_eq!(s.state, JobState::Cancelled);
    assert!(gone(leader).await, "leader {leader} survived");
    assert!(gone(grandchild).await, "grandchild {grandchild} survived");
    // Cancelling again is a no-op.
    assert!(!m.cancel(id).unwrap());
    assert_eq!(m.cancel(JobId(9999)), Err(JobError::NotFound(JobId(9999))));
}

#[tokio::test]
async fn sigterm_ignored_gets_sigkill_after_the_grace() {
    let m = JobManager::open(
        JobsConfig {
            kill_grace: Duration::from_millis(200),
            ..JobsConfig::default()
        },
        None,
    )
    .await;
    let mut events = m.subscribe();
    let id = m
        .submit(request(
            sh("trap '' TERM; sleep 120 & echo \"$$ $!\"; wait; wait"),
            &[],
        ))
        .await
        .unwrap();
    let pids = first_line(&mut events, id).await;
    let (leader, grandchild) = pids.split_once(' ').unwrap();
    let t = Instant::now();
    m.cancel(id).unwrap();
    let s = finished(&m, id).await;
    assert_eq!(s.state, JobState::Cancelled);
    assert!(t.elapsed() < Duration::from_secs(10));
    assert!(gone(leader).await && gone(grandchild).await);
}

#[tokio::test]
async fn timeout_stops_the_job_and_fails_it() {
    let m = JobManager::open(
        JobsConfig {
            kill_grace: Duration::from_millis(200),
            ..JobsConfig::default()
        },
        None,
    )
    .await;
    // On a busy machine the shell may not get to print in 300 ms: it then
    // gets longer. `finished` gives up long before the sleep ends.
    for timeout in [300, 3_000, 20_000].map(Duration::from_millis) {
        let mut req = request(sh("echo hi; sleep 120"), &[]);
        req.meta.timeout = Some(timeout);
        let id = m.submit(req).await.unwrap();
        let s = finished(&m, id).await;
        assert_eq!(s.state, JobState::Failed);
        assert!(s.timed_out);
        let out = m.output(id).await.unwrap();
        let texts: Vec<&str> = out.lines.iter().map(|l| l.text.as_str()).collect();
        assert!(texts.last().unwrap().starts_with("Timed out"), "{texts:?}");
        if texts.first() == Some(&"hi") {
            return;
        }
    }
    panic!("the output before the timeout is lost");
}

#[tokio::test]
async fn private_temp_dir_holds_the_output_file_and_is_removed() {
    let root = scratch("tmp");
    let m = JobManager::open(
        JobsConfig {
            temp_dir: Some(root.clone()),
            ..JobsConfig::default()
        },
        None,
    )
    .await;
    let mut spec = sh("pwd; ls -ld .; printf 'result' > \"$1\"").args(["sh", OUTPUT_FILE]);
    spec.output = OutputSource::File(OUTPUT_FILE.into());
    let id = m.submit(request(spec, &[])).await.unwrap();
    let s = finished(&m, id).await;
    assert_eq!(s.state, JobState::Done, "{s:?}");
    let out = m.output(id).await.unwrap();
    let cwd = &out.lines[0].text;
    assert!(
        Path::new(cwd).starts_with(&root),
        "{cwd} not under {root:?}"
    );
    assert!(
        out.lines[1].text.starts_with("drwx------"),
        "{}",
        out.lines[1].text
    );
    assert!(!Path::new(cwd).exists(), "job dir left behind");
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn proxy_env_is_dropped_unless_the_job_opts_in() {
    // Only this test reads these; other tests' children inheriting them is
    // harmless.
    std::env::set_var("HTTP_PROXY", "http://proxy.invalid:3128");
    std::env::set_var("https_proxy", "http://proxy.invalid:3128");
    let m = JobManager::open(JobsConfig::default(), None).await;
    let script = "echo \"[${HTTP_PROXY:-}][${https_proxy:-}][${KEEP:-}]\"";
    let mut spec = sh(script);
    spec.env.push(("KEEP".into(), "kept".into()));
    let id = m.submit(request(spec.clone(), &[])).await.unwrap();
    finished(&m, id).await;
    let line = m.output(id).await.unwrap().lines[0].text.clone();
    assert_eq!(line, "[][][kept]");
    let mut req = request(spec, &[]);
    req.meta.inherit_proxy_env = true;
    let id = m.submit(req).await.unwrap();
    finished(&m, id).await;
    let line = m.output(id).await.unwrap().lines[0].text.clone();
    assert_eq!(
        line,
        "[http://proxy.invalid:3128][http://proxy.invalid:3128][kept]"
    );
}

#[tokio::test]
async fn unvetted_runs_are_refused_before_anything_starts() {
    let m = JobManager::open(JobsConfig::default(), None).await;
    let mut req = request(sh("touch should-not-exist"), &["out.test"]);
    req.meta.scope = JobScope {
        decision: Decision::Denied,
        overridden: Some(ScopeOverride::now("tried anyway")),
    };
    assert_eq!(
        m.submit(req.clone()).await,
        Err(JobError::NotPermitted(Decision::Denied))
    );
    req.meta.scope = JobScope {
        decision: Decision::NeedsConfirmation,
        overridden: None,
    };
    assert_eq!(
        m.submit(req.clone()).await,
        Err(JobError::NotPermitted(Decision::NeedsConfirmation))
    );
    assert!(m.list(100).await.unwrap().is_empty());
    // Confirmed: runs, and the override is recorded.
    req.meta.scope.overridden = Some(ScopeOverride::now("confirmed in the run dialog"));
    req.spec = sh("true");
    let id = m.submit(req).await.unwrap();
    let s = finished(&m, id).await;
    assert_eq!(s.scope_decision, Decision::NeedsConfirmation);
    assert_eq!(
        s.scope_override.map(|o| o.reason),
        Some("confirmed in the run dialog".to_owned())
    );
}

#[tokio::test]
async fn queued_jobs_cancel_without_starting() {
    let m = JobManager::open(
        JobsConfig {
            max_concurrent: 1,
            kill_grace: Duration::from_millis(200),
            ..JobsConfig::default()
        },
        None,
    )
    .await;
    let a = m.submit(request(sh("sleep 30"), &[])).await.unwrap();
    let b = m.submit(request(sh("echo never"), &[])).await.unwrap();
    assert!(m.cancel(b).unwrap());
    let sb = finished(&m, b).await;
    assert_eq!((sb.state, sb.started), (JobState::Cancelled, None));
    m.cancel(a).unwrap();
    assert_eq!(finished(&m, a).await.state, JobState::Cancelled);
    assert_eq!(m.output(b).await.unwrap().total, 0);
}

#[tokio::test]
async fn jobs_cancelled_in_the_queue_are_stored_and_readable() {
    // Regression: an empty blob was stored with no codec and the record
    // then failed to load.
    let dir = scratch("queued");
    let store = AssetStore::open(dir.join("assets.sqlite"), AssetOptions::default())
        .await
        .unwrap();
    let m = JobManager::open(
        JobsConfig {
            max_concurrent: 1,
            kill_grace: Duration::from_millis(200),
            ..JobsConfig::default()
        },
        Some(store),
    )
    .await;
    let a = m.submit(request(sh("sleep 30"), &[])).await.unwrap();
    let b = m.submit(request(sh("echo never"), &[])).await.unwrap();
    let c = m.submit(request(sh("echo never"), &[])).await.unwrap();
    m.cancel(b).unwrap();
    // Shutdown cancels the running job and the queued one, and waits for
    // their rows.
    assert!(m.shutdown(Duration::from_secs(10)).await);
    let store = AssetStore::open(dir.join("assets.sqlite"), AssetOptions::default())
        .await
        .unwrap();
    let m = JobManager::open(JobsConfig::default(), Some(store)).await;
    for id in [a, b, c] {
        let rec = m.record(id).await.unwrap();
        assert_eq!(rec.summary.state, JobState::Cancelled, "{id}");
    }
    assert!(m.record(b).await.unwrap().transcript.is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn secrets_never_reach_output_storage_or_the_command() {
    let dir = scratch("secret");
    let store = AssetStore::open(dir.join("assets.sqlite"), AssetOptions::default())
        .await
        .unwrap();
    let m = JobManager::open(JobsConfig::default(), Some(store)).await;
    let mut req = request(
        sh("echo \"login admin:$1\"; echo \"$1\" >&2").args(["sh", "Canary-P4ss"]),
        &[],
    );
    req.meta.redactions = vec![Redaction {
        secret: "Canary-P4ss".into(),
        label: "admin".into(),
    }];
    let id = m.submit(req).await.unwrap();
    let s = finished(&m, id).await;
    assert!(!s.rerunnable, "commands with secrets are not kept");
    let rec = m.record(id).await.unwrap();
    let all = format!(
        "{} {:?} {:?} {}",
        rec.summary.display_command,
        rec.argv_redacted,
        rec.transcript,
        String::from_utf8_lossy(&rec.output)
    );
    assert!(!all.contains("Canary-P4ss"), "{all}");
    assert!(all.contains("«cred:admin»"), "{all}");
    assert!(matches!(
        m.rerun_request(id).await,
        Ok(_) | Err(JobError::NotRerunnable(_))
    ));
    let _ = std::fs::remove_dir_all(dir);
}

/// QA-2355: a finished job that ran with a credential file is never run
/// again from its own copy (its secret was wiped after the run, S6): the
/// re-run is refused with the reason, so the tool never gets an empty or
/// stale secret. Deleting, renaming the credential or losing the keychain
/// cannot change that (the action path, which reads the keychain again, is
/// the only way back).
#[tokio::test]
async fn a_finished_credential_job_is_never_rerun_with_its_wiped_secret() {
    let dir = scratch("cred-rerun");
    let store = AssetStore::open(dir.join("assets.sqlite"), AssetOptions::default())
        .await
        .unwrap();
    let m = JobManager::open(JobsConfig::default(), Some(store)).await;
    let mut req = request(
        sh("cat \"$1\"").args(["sh", hexe_core::creds::FILE_MARKER]),
        &[],
    );
    req.meta.secrets.push(hexe_core::jobs::JobSecret {
        secret: hexe_core::creds::Secret::new("Canary-P4ss"),
        label: "shopadmin".into(),
        file_args: vec![3],
        argv_args: Vec::new(),
        env: None,
    });
    let id = m.submit(req).await.unwrap();
    let s = finished(&m, id).await;
    assert_eq!(s.state, JobState::Done, "{s:?}");
    match m.rerun_request(id).await {
        Err(JobError::SecretNotKept { id: got, label }) => {
            assert_eq!(got, id);
            assert_eq!(label, "shopadmin");
        }
        Err(JobError::NotRerunnable(_)) => {}
        other => panic!("re-run must be refused, got {other:?}"),
    }
    let text = JobError::SecretNotKept {
        id,
        label: "shopadmin".into(),
    }
    .to_string();
    assert!(
        text.contains("not kept") && text.contains("run its action again"),
        "{text}"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn jobs_survive_a_project_reload() {
    let dir = scratch("reload");
    let db = dir.join("assets.sqlite");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tools/nmap_multi.xml");
    let xml = std::fs::read(&fixture).unwrap();
    let id = {
        let store = AssetStore::open(&db, AssetOptions::default())
            .await
            .unwrap();
        let m = JobManager::open(JobsConfig::default(), Some(store)).await;
        let spec = CommandSpec::new("cat").arg(fixture.to_str().unwrap());
        let mut req = request(spec, &["198.51.100.5"]);
        req.meta.parser = Some(Arc::new(Nmap));
        req.meta.label = "nmap: top 1000 ports".into();
        let id = m.submit(req).await.unwrap();
        let s = finished(&m, id).await;
        assert_eq!(s.state, JobState::Done, "{s:?}");
        assert!(s.results > 0);
        assert!(m.shutdown(Duration::from_secs(5)).await);
        id
    };
    // A row a crashed session left behind.
    let stale = {
        let store = AssetStore::open(&db, AssetOptions::default())
            .await
            .unwrap();
        let mut row = finished_summary_template();
        row.state = JobState::Running;
        store
            .insert_job(row, vec!["nmap".into()], None)
            .await
            .unwrap()
    };
    let store = AssetStore::open(&db, AssetOptions::default())
        .await
        .unwrap();
    let m = JobManager::open(JobsConfig::default(), Some(store)).await;
    let rows = m.list(100).await.unwrap();
    let s = rows.iter().find(|r| r.id == id).unwrap();
    assert_eq!(s.state, JobState::Done);
    assert_eq!(s.label, "nmap: top 1000 ports");
    assert_eq!(s.tool, "nmap");
    assert!(s.started.is_some() && s.ended.is_some());
    assert_eq!(s.exit_code, Some(0));
    assert_eq!(
        rows.iter().find(|r| r.id == stale).unwrap().state,
        JobState::Interrupted
    );
    let rec = m.record(id).await.unwrap();
    assert_eq!(rec.output, xml, "raw output round-trips through zstd");
    assert_eq!(rec.parsed.len(), s.results);
    assert!(rec.transcript.iter().any(|l| l.text.contains("<nmaprun")));
    assert_eq!(rec.argv_redacted, ["cat", fixture.to_str().unwrap()]);
    // Re-runnable from the stored command (scope to be re-checked).
    let again = m.rerun_request(id).await.unwrap();
    assert_eq!(again.spec.args, [fixture.to_str().unwrap()]);
    assert_eq!(again.meta.scope.decision, Decision::NeedsConfirmation);
    assert_eq!(
        m.output(id).await.unwrap().total,
        rec.transcript.len() as u64
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// RT9 (follow-up): a download stored by an older version carries a
/// command and `rerunnable: true`, but re-running it from that command
/// would fetch the file and drop it. It is refused by its action id.
#[tokio::test]
async fn an_old_stored_download_is_not_re_runnable() {
    let dir = scratch("old-download");
    let store = AssetStore::open(&dir.join("assets.sqlite"), AssetOptions::default())
        .await
        .unwrap();
    let mut row = finished_summary_template();
    row.action_id = "smb.nxc.get".into();
    row.state = JobState::Done;
    row.rerunnable = true; // as an older version wrote it
    let spec = StoredSpec::of(&CommandSpec::new("nxc").arg("smb").arg("--get-file"));
    let id = store
        .insert_job(row, vec!["nxc".into()], Some(spec))
        .await
        .unwrap();
    let m = JobManager::open(JobsConfig::default(), Some(store)).await;
    let rows = m.list(10).await.unwrap();
    assert!(!rows.iter().find(|r| r.id == id).unwrap().rerunnable);
    assert!(
        matches!(m.rerun_request(id).await, Err(JobError::NotRerunnable(j)) if j == id),
        "an old download must not be re-run from its command"
    );
    let _ = std::fs::remove_dir_all(dir);
}

fn finished_summary_template() -> JobSummary {
    JobSummary {
        id: JobId(0),
        action_id: "nmap".into(),
        action_version: 0,
        label: "nmap".into(),
        tool: "nmap".into(),
        target: "10.0.0.9".into(),
        hosts: vec!["10.0.0.9".into()],
        state: JobState::Queued,
        queued: std::time::SystemTime::now(),
        started: None,
        ended: None,
        exit_code: None,
        signal: None,
        timed_out: false,
        display_command: "nmap 10.0.0.9".into(),
        scope_decision: Decision::Allowed,
        scope_override: None,
        results: 0,
        truncated: false,
        error: None,
        lines: 0,
        host_id: None,
        service_id: None,
        rerunnable: false,
        import: None,
        urls: None,
    }
}

#[tokio::test]
async fn long_lines_split_on_character_boundaries() {
    let runner = ToolRunner {
        max_line: 4,
        ..ToolRunner::default()
    };
    let mut h = runner
        .spawn(&CommandSpec::new("printf").arg("aé€😀b"))
        .unwrap();
    let mut lines = Vec::new();
    while let Some(ev) = h.next_event().await {
        if let ToolEvent::Stdout(l) = ev {
            lines.push(l);
        }
    }
    assert!(lines.iter().all(|l| !l.contains('\u{FFFD}')), "{lines:?}");
    assert_eq!(lines.concat(), "aé€😀b");
    assert!(lines.iter().all(|l| l.len() <= 4), "{lines:?}");
}

// ---- QA (S4) regressions ---------------------------------------------------

/// The first `n` stdout lines job `id` prints.
async fn stdout_lines(
    events: &mut broadcast::Receiver<JobEvent>,
    id: JobId,
    n: usize,
) -> Vec<String> {
    let wait = async {
        let mut got = Vec::new();
        loop {
            match events.recv().await {
                Ok(JobEvent::Output { id: j, lines }) if j == id => {
                    got.extend(
                        lines
                            .into_iter()
                            .filter(|l| l.stream == Stream::Stdout)
                            .map(|l| l.text),
                    );
                    if got.len() >= n {
                        return got;
                    }
                }
                Ok(_) => {}
                Err(e) => panic!("events: {e}"),
            }
        }
    };
    tokio::time::timeout(LIMIT, wait).await.expect("no output")
}

/// Regression: a descendant that left the job's process group with
/// `setsid` (its own session) survived cancel. The Linux token sweep kills
/// it, both on cancel and when the job exits by itself.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn setsid_escapees_are_killed_on_cancel_and_on_exit() {
    let m = JobManager::open(
        JobsConfig {
            kill_grace: Duration::from_millis(200),
            ..JobsConfig::default()
        },
        None,
    )
    .await;
    let mut events = m.subscribe();
    // Cancel: the escapee is in a new session; the leader waits.
    let script = "setsid sh -c 'echo $$; exec sleep 120' </dev/null 2>/dev/null & sleep 120";
    let id = m.submit(request(sh(script), &[])).await.unwrap();
    let pid = stdout_lines(&mut events, id, 1).await.remove(0);
    assert!(alive(&pid), "escapee {pid} not started");
    m.cancel(id).unwrap();
    assert_eq!(finished(&m, id).await.state, JobState::Cancelled);
    assert!(gone(&pid).await, "setsid escapee {pid} survived cancel");

    // Exit: the leader returns at once, leaving a daemon behind.
    let script = "setsid sh -c 'exec sleep 120' </dev/null >/dev/null 2>&1 & echo $!";
    let id = m.submit(request(sh(script), &[])).await.unwrap();
    let pid = stdout_lines(&mut events, id, 1).await.remove(0);
    assert_eq!(finished(&m, id).await.state, JobState::Done);
    assert!(gone(&pid).await, "setsid daemon {pid} outlived its job");
}

/// Cleanup of the job directory never follows a symlink the tool planted:
/// the links go, their targets (outside the dir) stay.
#[tokio::test]
async fn cleanup_never_follows_symlinks_out_of_the_job_dir() {
    let root = scratch("symlink-root");
    let outside = scratch("symlink-victim");
    std::fs::write(outside.join("precious.txt"), b"keep me").unwrap();
    let m = JobManager::open(
        JobsConfig {
            temp_dir: Some(root.clone()),
            ..JobsConfig::default()
        },
        None,
    )
    .await;
    let script = "ln -s \"$1\" dirlink; ln -s \"$1/precious.txt\" filelink; \
                  mkdir sub; ln -s \"$1\" sub/deep; printf x > \"$2\"";
    let mut spec = sh(script).args(["sh", outside.to_str().unwrap(), OUTPUT_FILE]);
    spec.output = OutputSource::File(OUTPUT_FILE.into());
    let id = m.submit(request(spec, &[])).await.unwrap();
    assert_eq!(finished(&m, id).await.state, JobState::Done);
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0, "job dir left");
    assert_eq!(
        std::fs::read(outside.join("precious.txt")).unwrap(),
        b"keep me",
        "cleanup followed a symlink out of the job dir"
    );
    assert!(outside.is_dir());
    let _ = std::fs::remove_dir_all(root);
    let _ = std::fs::remove_dir_all(outside);
}

/// Quitting is bounded even when a job ignores SIGTERM and the configured
/// grace is longer than the quit bound: shutdown escalates to SIGKILL and
/// the job is still stored as cancelled (not interrupted).
#[tokio::test]
async fn shutdown_is_bounded_when_sigterm_is_ignored() {
    let dir = scratch("quit");
    let store = AssetStore::open(dir.join("assets.sqlite"), AssetOptions::default())
        .await
        .unwrap();
    let m = JobManager::open(
        JobsConfig {
            kill_grace: Duration::from_secs(60),
            ..JobsConfig::default()
        },
        Some(store),
    )
    .await;
    let mut events = m.subscribe();
    let id = m
        .submit(request(
            sh("trap '' TERM; sleep 120 & echo \"$$ $!\"; wait; wait"),
            &[],
        ))
        .await
        .unwrap();
    let pids = first_line(&mut events, id).await;
    let (leader, child) = pids.split_once(' ').unwrap();
    let t = Instant::now();
    assert!(m.shutdown(Duration::from_millis(1500)).await, "cut off");
    // Far below the 60 s grace, which is what a quit that waited would take.
    assert!(t.elapsed() < Duration::from_secs(20), "{:?}", t.elapsed());
    assert!(gone(leader).await && gone(child).await);
    let store = AssetStore::open(dir.join("assets.sqlite"), AssetOptions::default())
        .await
        .unwrap();
    let m = JobManager::open(JobsConfig::default(), Some(store)).await;
    assert_eq!(
        m.record(id).await.unwrap().summary.state,
        JobState::Cancelled
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// A 60k-line flood: the job finishes, memory stays at the scrollback cap,
/// the stored transcript at its cap (flagged truncated), and the line
/// count is exact.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_60k_line_flood_stays_within_the_caps() {
    let dir = scratch("flood");
    let store = AssetStore::open(dir.join("assets.sqlite"), AssetOptions::default())
        .await
        .unwrap();
    let m = JobManager::open(
        JobsConfig {
            scrollback_lines: 1000,
            transcript_cap: 64 * 1024,
            ..JobsConfig::default()
        },
        Some(store),
    )
    .await;
    let id = m
        .submit(request(
            sh("i=0; while [ $i -lt 60000 ]; do echo \"line $i\"; i=$((i+1)); done"),
            &[],
        ))
        .await
        .unwrap();
    let s = finished(&m, id).await;
    assert_eq!(s.state, JobState::Done);
    let rec = m.record(id).await.unwrap();
    assert!(rec.summary.truncated);
    let stored: usize = rec.transcript.iter().map(|l| l.text.len() + 3).sum();
    assert!(stored <= 64 * 1024, "{stored}");
    assert_eq!(rec.transcript.first().unwrap().text, "line 0");
    // The session's scrollback: the newest 1000 of 60 001 lines.
    let m2 = JobManager::open(
        JobsConfig {
            scrollback_lines: 1000,
            ..JobsConfig::default()
        },
        None,
    )
    .await;
    let id = m2
        .submit(request(
            sh("i=0; while [ $i -lt 60000 ]; do echo \"line $i\"; i=$((i+1)); done"),
            &[],
        ))
        .await
        .unwrap();
    finished(&m2, id).await;
    let live = m2.output(id).await.unwrap();
    assert_eq!(live.lines.len(), 1000);
    assert_eq!(live.total, 60_001, "60000 lines + the exit note");
    assert_eq!(live.lines.last().unwrap().text, "Exited with code 0");
    assert_eq!(live.lines[998].text, "line 59999");
    let _ = std::fs::remove_dir_all(dir);
}

/// Lists that show results read them without the output (JB).
#[tokio::test]
async fn results_come_without_the_output() {
    let dir = scratch("results-only");
    let store = AssetStore::open(dir.join("assets.sqlite"), AssetOptions::default())
        .await
        .unwrap();
    let m = JobManager::open(JobsConfig::default(), Some(store)).await;
    let id = m
        .submit(request(sh("echo one; echo two"), &[]))
        .await
        .unwrap();
    finished(&m, id).await;
    let whole = m.record(id).await.unwrap();
    assert!(!whole.output.is_empty() && !whole.transcript.is_empty());
    let slim = m.results(id).await.unwrap();
    assert!(slim.output.is_empty() && slim.transcript.is_empty());
    assert_eq!(slim.parsed, whole.parsed);
    assert_eq!(slim.fresh, whole.fresh);
    let _ = std::fs::remove_dir_all(dir);
}

/// A missing binary teaches instead of printing an OS error (UX §8 #5).
#[tokio::test]
async fn a_missing_tool_says_it_is_not_installed() {
    let m = JobManager::open(JobsConfig::default(), None).await;
    let mut req = request(CommandSpec::new("hexe-no-such-tool-x9"), &[]);
    req.meta.parser = Some(Arc::new(Nmap));
    let id = m.submit(req).await.unwrap();
    let s = finished(&m, id).await;
    assert_eq!(s.state, JobState::Failed);
    assert_eq!(s.error.as_deref(), Some("not installed"));
    let out = m.output(id).await.unwrap();
    assert_eq!(
        out.lines[0].text,
        "nmap is not installed (not found on PATH) · install it, then r runs the job again"
    );
    // Another spawn error keeps its text, without Rust's "(os error N)".
    let id = m
        .submit(request(CommandSpec::new("/dev/null"), &[]))
        .await
        .unwrap();
    let e = finished(&m, id).await.error.unwrap();
    assert!(e.starts_with("could not start /dev/null: "), "{e}");
    assert!(!e.contains("os error"), "{e}");
}

/// Scope is checked again at submit, against the scope *now*.
#[tokio::test]
async fn submit_vetted_rechecks_the_current_scope() {
    use hexe_core::tools::{AlwaysAllow, AlwaysConfirm, TargetPolicy};
    #[derive(Debug)]
    struct Deny;
    impl TargetPolicy for Deny {
        fn check(&self, _: &str) -> Decision {
            Decision::Denied
        }
    }
    let m = JobManager::open(JobsConfig::default(), None).await;
    let req = request(sh("true"), &["a.test"]);
    // Excluded since the dialog: never runs, override or not.
    let mut over = req.clone();
    over.meta.scope = JobScope {
        decision: Decision::NeedsConfirmation,
        overridden: Some(ScopeOverride::now("confirmed")),
    };
    assert_eq!(
        m.submit_vetted(over.clone(), &Deny).await,
        Err(JobError::NotPermitted(Decision::Denied))
    );
    // In scope when confirmed, out of scope now: review again.
    assert_eq!(
        m.submit_vetted(req.clone(), &AlwaysConfirm).await,
        Err(JobError::ScopeChanged {
            vetted: Decision::Allowed,
            now: Decision::NeedsConfirmation
        })
    );
    // Toast-ready words: no verdict names (UX jobs §9 #2).
    assert_eq!(
        JobError::NotPermitted(Decision::Denied).to_string(),
        "target excluded from scope"
    );
    assert_eq!(
        JobError::ScopeChanged {
            vetted: Decision::Allowed,
            now: Decision::NeedsConfirmation
        }
        .to_string(),
        "scope changed · review it again"
    );
    // A retargeting argument the in-scope verdict did not account for.
    let mut proxy = request(
        CommandSpec::new("ffuf").args(["-u", "https://a.test/FUZZ", "-x", "http://p:1"]),
        &["a.test"],
    );
    proxy.meta.target = "https://a.test/FUZZ".into();
    assert!(matches!(
        m.submit_vetted(proxy, &AlwaysAllow).await,
        Err(JobError::ScopeChanged { .. })
    ));
    assert!(m.list(10).await.unwrap().is_empty(), "nothing was queued");
    // Overridden and still out of scope: runs, override kept.
    let id = m.submit_vetted(over, &AlwaysConfirm).await.unwrap();
    assert!(finished(&m, id).await.scope_override.is_some());
    // In scope now: recorded as allowed, no override.
    let id = m.submit_vetted(req, &AlwaysAllow).await.unwrap();
    let s = finished(&m, id).await;
    assert_eq!(
        (s.scope_decision, s.scope_override),
        (Decision::Allowed, None)
    );
}

/// A command with an inline credential is not kept for re-runs even when
/// no redaction was declared.
#[tokio::test]
async fn inline_credentials_are_not_kept_for_reruns() {
    let dir = scratch("inline-secret");
    let store = AssetStore::open(dir.join("assets.sqlite"), AssetOptions::default())
        .await
        .unwrap();
    let m = JobManager::open(JobsConfig::default(), Some(store)).await;
    let id = m
        .submit(request(
            CommandSpec::new("true").args(["-H", "Authorization: Bearer Canary"]),
            &[],
        ))
        .await
        .unwrap();
    let s = finished(&m, id).await;
    assert!(!s.rerunnable);
    assert!(m.record(id).await.unwrap().spec.is_none());
    assert!(matches!(
        m.rerun_request(id).await,
        Ok(_) | Err(JobError::NotRerunnable(_))
    ));
    let _ = std::fs::remove_dir_all(dir);
}

/// QA-152: an inline credential (`-H "Authorization: Bearer …"`) never
/// reaches the database file: not the argv, not the display command, not
/// the transcript, not the raw output, not the results. The stored command
/// keeps the header name.
#[tokio::test]
async fn inline_credentials_never_reach_the_database_file() {
    const CANARY: &str = "QaCanary-152-zz";
    let dir = scratch("inline-canary");
    let db = dir.join("assets.sqlite");
    let store = AssetStore::open(&db, AssetOptions::default())
        .await
        .unwrap();
    let m = JobManager::open(JobsConfig::default(), Some(store)).await;
    // The fake tool echoes the secret argument to both streams.
    let header = format!("Authorization: Bearer {CANARY}");
    let spec = sh("echo \"sent $2\"; echo \"$2\" >&2").args(["sh", "-H", header.as_str()]);
    let id = m.submit(request(spec, &[])).await.unwrap();
    let s = finished(&m, id).await;
    assert_eq!(s.state, JobState::Done, "{s:?}");
    assert!(
        s.display_command.contains("'Authorization: «redacted»'"),
        "{}",
        s.display_command
    );
    let rec = m.record(id).await.unwrap();
    assert!(rec
        .argv_redacted
        .contains(&"Authorization: «redacted»".to_owned()));
    let shown: Vec<&str> = rec.transcript.iter().map(|l| l.text.as_str()).collect();
    assert!(
        shown.contains(&"sent Authorization: «redacted»"),
        "{shown:?}"
    );
    assert!(m.shutdown(Duration::from_secs(5)).await);
    drop(m);
    // The raw files, WAL and journal included.
    let mut bytes = Vec::new();
    for entry in std::fs::read_dir(&dir).unwrap() {
        bytes.extend(std::fs::read(entry.unwrap().path()).unwrap_or_default());
    }
    assert!(!bytes.is_empty());
    assert!(
        !bytes.windows(CANARY.len()).any(|w| w == CANARY.as_bytes()),
        "the secret is in the database file"
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// QA-351: a credential header outside the six shared names
/// (`X-Session-Token`, `Private-Token`, `X-Access-Key`) is masked by the
/// same name rule as ffuf imports (`redact::secret_header_name`) and never
/// reaches the database file; a plain header (`X-Trace`) is kept.
#[tokio::test]
async fn credential_like_headers_never_reach_the_database_file() {
    const CANARY: &str = "QaCanary-351-zz";
    let dir = scratch("header-canary");
    let db = dir.join("assets.sqlite");
    let store = AssetStore::open(&db, AssetOptions::default())
        .await
        .unwrap();
    let m = JobManager::open(JobsConfig::default(), Some(store)).await;
    let session = format!("X-Session-Token: {CANARY}-a");
    let private = format!("Private-Token: {CANARY}-b");
    let access = format!("'X-Access-Key': {CANARY}-c");
    let spec = sh("echo \"sent $2 $4 $6\"").args([
        "sh",
        "-H",
        session.as_str(),
        "-H",
        private.as_str(),
        "-H",
        access.as_str(),
        "-H",
        "X-Trace: 7",
    ]);
    let id = m.submit(request(spec, &[])).await.unwrap();
    let s = finished(&m, id).await;
    assert_eq!(s.state, JobState::Done, "{s:?}");
    assert!(!s.rerunnable, "a credential inline: not kept for re-runs");
    assert!(!s.display_command.contains(CANARY), "{}", s.display_command);
    let rec = m.record(id).await.unwrap();
    assert!(rec
        .argv_redacted
        .contains(&"X-Session-Token: «redacted»".to_owned()));
    assert!(rec.argv_redacted.contains(&"X-Trace: 7".to_owned()));
    assert!(m.shutdown(Duration::from_secs(5)).await);
    drop(m);
    let mut bytes = Vec::new();
    for entry in std::fs::read_dir(&dir).unwrap() {
        bytes.extend(std::fs::read(entry.unwrap().path()).unwrap_or_default());
    }
    assert!(!bytes.is_empty());
    assert!(
        !bytes.windows(CANARY.len()).any(|w| w == CANARY.as_bytes()),
        "the secret is in the database file"
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// QA-155: a job directory that cannot be created says why in the Output
/// tab, in plain words (no `(os error N)`), and what to check.
#[tokio::test]
async fn a_job_dir_failure_explains_itself_in_the_output() {
    let dir = scratch("no-temp");
    let missing = dir.join("does-not-exist");
    let m = JobManager::open(
        JobsConfig {
            temp_dir: Some(missing.clone()),
            ..JobsConfig::default()
        },
        None,
    )
    .await;
    let id = m.submit(request(sh("echo never"), &[])).await.unwrap();
    let s = finished(&m, id).await;
    assert_eq!(s.state, JobState::Failed);
    assert_eq!(
        s.error.as_deref(),
        Some("cannot create the job directory: No such file or directory")
    );
    let out = m.output(id).await.unwrap();
    let line = &out.lines.first().expect("an output line").text;
    assert_eq!(
        *line,
        format!(
            "Could not create the job directory in {}: No such file or directory · check [jobs] temp_dir",
            missing.display()
        )
    );
    assert!(!line.contains("os error"), "{line}");
    let _ = std::fs::remove_dir_all(dir);
}

/// QA-156: each stream keeps its order, and lines written with a pause
/// between them are shown in the order they were written, across streams.
/// (Lines written at the same instant to both pipes have no order hexe
/// can recover: see the runner's module docs.)
#[tokio::test]
async fn output_streams_keep_their_order_and_interleave_by_arrival() {
    let m = JobManager::open(JobsConfig::default(), None).await;
    let script = "for i in 1 2 3; do echo out$i; done; sleep 0.3; \
                  echo err1 >&2; sleep 0.3; echo out4; sleep 0.3; \
                  for i in 2 3 4; do echo err$i >&2; done";
    let id = m.submit(request(sh(script), &[])).await.unwrap();
    finished(&m, id).await;
    let lines = m.output(id).await.unwrap().lines;
    let of = |s: Stream| -> Vec<String> {
        lines
            .iter()
            .filter(|l| l.stream == s)
            .map(|l| l.text.clone())
            .collect()
    };
    assert_eq!(of(Stream::Stdout), ["out1", "out2", "out3", "out4"]);
    assert_eq!(of(Stream::Stderr), ["err1", "err2", "err3", "err4"]);
    let order: Vec<&str> = lines
        .iter()
        .filter(|l| l.stream != Stream::Info)
        .map(|l| l.text.as_str())
        .collect();
    let at = |t: &str| order.iter().position(|x| *x == t).unwrap();
    assert!(at("out3") < at("err1"), "{order:?}");
    assert!(at("err1") < at("out4"), "{order:?}");
    assert!(at("out4") < at("err2"), "{order:?}");
}

/// Whether `pid` is a live process (not gone, not a zombie).
#[cfg(target_os = "linux")]
fn running(pid: &str) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|st| {
        st.rsplit_once(')')
            .and_then(|(_, rest)| rest.split_whitespace().next())
            .is_some_and(|state| state != "Z")
    })
}

/// QA-151 (defence in depth): a job's leader dies with hexe even when no
/// shutdown runs. The stand-in for hexe is this test binary re-run as a
/// helper: it starts a grouped run through the same runner, reports the
/// leader's pid and is then killed with SIGKILL.
///
/// Ignored: killing leaders when hexe dies hard (PR_SET_PDEATHSIG) is a
/// pending user decision (PROJECT_CHECKLIST.md follow-up S4+); today the
/// leader survives a `kill -9` of hexe.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "decision pending: PR_SET_PDEATHSIG needs unsafe pre_exec (checklist S4+)"]
fn a_job_leader_dies_when_hexe_is_killed() {
    use std::io::{BufRead as _, Write as _};
    if std::env::var_os("HEXE_TEST_PDEATHSIG_CHILD").is_some() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let options = hexe_core::tools::SpawnOptions {
                own_process_group: true,
                ..hexe_core::tools::SpawnOptions::default()
            };
            let h = ToolRunner::default()
                .spawn_with(&CommandSpec::new("sleep").arg("7781"), &options)
                .unwrap();
            println!("leader {}", h.pid().unwrap());
            std::io::stdout().flush().unwrap();
            tokio::time::sleep(Duration::from_secs(60)).await;
        });
        return;
    }
    let exe = std::env::current_exe().unwrap();
    let mut child = std::process::Command::new(exe)
        .args([
            "--exact",
            "a_job_leader_dies_when_hexe_is_killed",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("HEXE_TEST_PDEATHSIG_CHILD", "1")
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = std::io::BufReader::new(child.stdout.take().unwrap());
    let mut pid = None;
    let mut line = String::new();
    while pid.is_none() {
        line.clear();
        if out.read_line(&mut line).unwrap() == 0 {
            break;
        }
        // libtest prints `test <name> ... ` on the same line first.
        pid = line.split_once("leader ").map(|(_, p)| p.trim().to_owned());
    }
    let Some(pid) = pid else {
        let _ = child.kill();
        panic!("the helper never reported its job leader");
    };
    assert!(running(&pid), "leader {pid} runs");
    child.kill().unwrap();
    let _ = child.wait();
    let start = Instant::now();
    while running(&pid) {
        if start.elapsed() > LIMIT {
            let _ = std::process::Command::new("kill")
                .args(["-9", &pid])
                .status();
            panic!("leader {pid} outlived the killed hexe");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Live events of job `id` until it ends.
async fn live_until_done(
    events: &mut broadcast::Receiver<JobEvent>,
    id: JobId,
) -> Vec<hexe_core::jobs::JobLive> {
    let wait = async {
        let mut seen = Vec::new();
        loop {
            match events.recv().await {
                Ok(JobEvent::Live { id: j, live }) if j == id => seen.push(live),
                Ok(JobEvent::Changed(s)) if s.id == id && s.state.is_finished() => {
                    return seen;
                }
                Ok(_) => {}
                Err(e) => panic!("events: {e}"),
            }
        }
    };
    tokio::time::timeout(LIMIT, wait).await.expect("no end")
}

/// QA-187 (L2): ffuf's progress (`\r\x1b[2K:: Progress: …`, no newline)
/// streams as live progress while it runs, the stored lines carry no
/// `\r` or CSI debris, and the raw output stays as the tool wrote it.
#[tokio::test]
async fn ffuf_progress_streams_live_and_output_is_clean() {
    let dir = scratch("progress");
    let store = AssetStore::open(dir.join("assets.sqlite"), AssetOptions::default())
        .await
        .unwrap();
    let m = JobManager::open(JobsConfig::default(), Some(store)).await;
    let mut events = m.subscribe();
    // ffuf's own shape: `\r\x1b[2K` before each redraw, a newline at the end.
    let script = "echo ' :: Method : GET' >&2; \
        for i in 1 2 3; do \
          printf '\\r\\033[2K:: Progress: [%d/3] :: Job [1/1] :: 40 req/sec :: Duration: [0:00:0%d] :: Errors: 0 ::' $i $i >&2; \
          sleep 0.4; \
        done; printf '\\n' >&2; \
        printf '\\033[2K\\r\\033[1;32mfound\\033[0m\\n'";
    let id = m.submit(request(sh(script), &[])).await.unwrap();
    let live = live_until_done(&mut events, id).await;
    let counts: Vec<u64> = live
        .iter()
        .filter_map(|l| l.progress.map(|p| p.done))
        .collect();
    assert!(counts.contains(&1) && counts.contains(&2), "{live:?}");
    let p = live.iter().rev().find_map(|l| l.progress).unwrap();
    assert_eq!((p.total, p.rate, p.errors), (3, Some(40), Some(0)));
    for l in &live {
        if let Some(text) = &l.line {
            assert!(text.starts_with(":: Progress: ["), "{text:?}");
            assert!(!text.contains(['\r', '\u{1b}']), "{text:?}");
            assert_eq!(l.stream, Stream::Stderr);
        }
    }
    let s = finished(&m, id).await;
    assert_eq!(s.state, JobState::Done, "{s:?}");
    let lines = m.output(id).await.unwrap().lines;
    let texts: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
    assert!(
        texts.contains(
            &":: Progress: [3/3] :: Job [1/1] :: 40 req/sec :: Duration: [0:00:03] :: Errors: 0 ::"
        ),
        "{texts:?}"
    );
    assert!(texts.contains(&"found"), "{texts:?}");
    for t in &texts {
        assert!(!t.contains(['\r', '\u{1b}']), "{t:?}");
    }
    // Earlier redraws were overwritten, not kept as lines.
    assert!(!texts.iter().any(|t| t.contains("[1/3]")), "{texts:?}");
    // The raw output (what a parser reads) is untouched.
    let rec = m.record(id).await.unwrap();
    assert_eq!(rec.output, b"\x1b[2K\r\x1b[1;32mfound\x1b[0m\n");
    // So is the stored transcript (cleaned lines, the same as live).
    assert!(rec.transcript.iter().any(|l| l.text == "found"));
    let _ = std::fs::remove_dir_all(dir);
}

/// nmap's `--stats-every` lines end with a newline: they are output lines
/// and progress of the phase they name, gone when nmap says it is over.
#[tokio::test]
async fn nmap_timing_lines_are_progress_and_output() {
    let m = JobManager::open(JobsConfig::default(), None).await;
    let mut events = m.subscribe();
    let script = "echo 'Service scan Timing: About 48.00% done; ETC: 14:03 (0:00:48 remaining)'; \
        sleep 0.4; echo 'Completed Service scan at 14:03, 6.02s elapsed (1 service on 1 host)'; \
        sleep 0.4";
    let id = m.submit(request(sh(script), &[])).await.unwrap();
    let live = live_until_done(&mut events, id).await;
    let p = live.iter().find_map(|l| l.progress).unwrap();
    assert_eq!(
        (p.percent(), p.phase, p.eta()),
        (
            48,
            Some(hexe_core::jobs::JobPhase::Services),
            Some(Duration::from_secs(48))
        )
    );
    assert_eq!(live.last().and_then(|l| l.progress), None, "{live:?}");
    let lines = m.output(id).await.unwrap().lines;
    assert!(lines
        .iter()
        .any(|l| l.text.starts_with("Service scan Timing")));
}

/// A run that fails says why in the tool's own last words on stderr; one
/// that ends well, or says nothing there, has no reason.
#[tokio::test]
async fn a_failed_job_keeps_its_last_error_line() {
    let m = JobManager::open(JobsConfig::default(), None).await;
    let run = |script: &'static str| {
        let m = m.clone();
        async move {
            let id = m.submit(request(sh(script), &[])).await.unwrap();
            finished(&m, id).await
        }
    };
    let s = run("echo first >&2; echo ' could not connect ' >&2; echo >&2; exit 1").await;
    assert_eq!(s.error.as_deref(), Some("could not connect"));
    // nmap's last word on a fatal error is not the reason.
    let s = run("echo 'needs root privileges.' >&2; echo 'QUITTING!' >&2; exit 1").await;
    assert_eq!(s.error.as_deref(), Some("needs root privileges."));
    assert_eq!(run("echo 'QUITTING!' >&2; exit 1").await.error, None);
    let long = run("head -c 5000 /dev/zero | tr '\\0' x >&2; exit 1").await;
    assert_eq!(long.error.map(|e| e.len()), Some(300));
    assert_eq!(run("echo out; exit 3").await.error, None);
    assert_eq!(run("echo warn >&2").await.error, None);
}

/// QA-187: the QA fake's shape (`\x1b[2K… \r` after each redraw, ended
/// before any newline) still ends with the last redraw as a line.
#[tokio::test]
async fn trailing_carriage_returns_leave_the_last_redraw() {
    let m = JobManager::open(JobsConfig::default(), None).await;
    let mut events = m.subscribe();
    let script = "for i in 1 2; do \
          printf '\\033[2K:: Progress: [%d/9] :: Job [1/1] :: 7 req/sec ::\\r' $i; sleep 0.4; \
        done; exit 2";
    let id = m.submit(request(sh(script), &[])).await.unwrap();
    let live = live_until_done(&mut events, id).await;
    assert!(
        live.iter().any(|l| l.progress.is_some_and(|p| p.done == 1)),
        "{live:?}"
    );
    let s = finished(&m, id).await;
    assert_eq!((s.state, s.exit_code), (JobState::Failed, Some(2)));
    let texts: Vec<String> = m
        .output(id)
        .await
        .unwrap()
        .lines
        .into_iter()
        .filter(|l| l.stream == Stream::Stdout)
        .map(|l| l.text)
        .collect();
    assert_eq!(texts, [":: Progress: [2/9] :: Job [1/1] :: 7 req/sec ::"]);
}

/// A tool redrawing a line that is not ffuf's progress: the line is
/// shown as it is, with no progress.
#[tokio::test]
async fn other_redrawn_lines_are_live_without_progress() {
    let m = JobManager::open(JobsConfig::default(), None).await;
    let mut events = m.subscribe();
    let script = "for i in 1 2; do printf '\\rscanning %d%%' $i; sleep 0.4; done; echo";
    let id = m.submit(request(sh(script), &[])).await.unwrap();
    let live = live_until_done(&mut events, id).await;
    assert!(
        live.iter()
            .any(|l| l.line.as_deref() == Some("scanning 1%") && l.progress.is_none()),
        "{live:?}"
    );
}

/// L2 review: a flood of redraws is announced at most every
/// `LIVE_INTERVAL` (plus the first one), and the newest progress still
/// gets out while the tool keeps going.
#[tokio::test]
async fn a_redraw_flood_is_throttled() {
    let m = JobManager::open(JobsConfig::default(), None).await;
    let mut events = m.subscribe();
    let script = "i=0; while [ $i -lt 30000 ]; do \
        printf '\\r:: Progress: [%d/30000] ::' $i; i=$((i+1)); done; \
        printf '\\r:: Progress: [30000/30000] ::'; sleep 0.6; echo";
    let started = Instant::now();
    let id = m.submit(request(sh(script), &[])).await.unwrap();
    let live = live_until_done(&mut events, id).await;
    let took = started.elapsed();
    let most = took.as_millis() / hexe_core::jobs::LIVE_INTERVAL.as_millis() + 2;
    assert!(
        (live.len() as u128) <= most,
        "{} announcements in {took:?}",
        live.len()
    );
    // The tool paused on its last redraw: that one was announced.
    assert!(
        live.iter()
            .any(|l| l.progress.is_some_and(|p| p.done == 30_000)),
        "{:?}",
        live.last()
    );
}

/// L2 review: a live line is an unfinished line, so a secret still being
/// written when it is announced (`admin:Canary-P`, the rest not read yet)
/// must not show its start; a secret broken up by colour codes is masked
/// once they are stripped; the finished line is masked as before.
#[tokio::test]
async fn live_lines_never_show_a_secret_or_its_start() {
    let m = JobManager::open(JobsConfig::default(), None).await;
    let mut events = m.subscribe();
    let script = "printf '\\rtry admin:Canary-P'; sleep 0.6; \
        printf '4ss\\r\\033[2Kcolour Canary-\\033[0mP4ss'; sleep 0.6; \
        printf ' ok\\n'";
    let mut req = request(sh(script), &[]);
    req.meta.redactions = vec![Redaction {
        secret: "Canary-P4ss".into(),
        label: "admin".into(),
    }];
    let id = m.submit(req).await.unwrap();
    let live = live_until_done(&mut events, id).await;
    let shown: Vec<&str> = live.iter().filter_map(|l| l.line.as_deref()).collect();
    assert!(
        shown.iter().any(|l| l.starts_with("try admin:")),
        "{live:?}"
    );
    assert!(shown.iter().any(|l| l.starts_with("colour ")), "{live:?}");
    for l in &shown {
        assert!(!l.contains("Can"), "secret start shown live: {l:?}");
        assert!(!l.contains("P4ss"), "secret shown live: {l:?}");
    }
    let texts: Vec<String> = m
        .output(id)
        .await
        .unwrap()
        .lines
        .into_iter()
        .filter(|l| l.stream == Stream::Stdout)
        .map(|l| l.text)
        .collect();
    assert_eq!(texts, ["colour «cred:admin» ok"]);
}

/// L2 QA: a secret a tool splits with colour codes never reaches the
/// stored raw output, the shown lines or the transcript.
#[tokio::test]
async fn a_secret_split_by_colour_codes_is_not_stored() {
    let dir = scratch("csi-secret");
    let store = AssetStore::open(dir.join("assets.sqlite"), AssetOptions::default())
        .await
        .unwrap();
    let m = JobManager::open(JobsConfig::default(), Some(store)).await;
    let mut req = request(
        sh("printf 'login admin:\\033[1mCanary-\\033[0mP4ss\\033[0m ok\\n'"),
        &[],
    );
    req.meta.redactions = vec![Redaction {
        secret: "Canary-P4ss".into(),
        label: "admin".into(),
    }];
    let id = m.submit(req).await.unwrap();
    finished(&m, id).await;
    let rec = m.record(id).await.unwrap();
    let raw = String::from_utf8_lossy(&rec.output).into_owned();
    assert!(!raw.contains("Canary") && !raw.contains("P4ss"), "{raw:?}");
    assert_eq!(raw, "login admin:\u{1b}[1m«cred:admin»\u{1b}[0m ok\n");
    let shown: Vec<String> = m
        .output(id)
        .await
        .unwrap()
        .lines
        .into_iter()
        .map(|l| l.text)
        .collect();
    assert!(
        shown.iter().any(|l| l == "login admin:«cred:admin» ok"),
        "{shown:?}"
    );
    assert!(!format!("{:?}", rec.transcript).contains("P4ss"));
    let _ = std::fs::remove_dir_all(dir);
}

/// QA-198, QA-206: a secret a tool prints with any escape sequence,
/// control (also a raw 8-bit C1 byte or a lone ESC) or format character inside it is masked in the stored raw output, the
/// transcript, the shown lines and the live line.
#[tokio::test]
async fn a_secret_split_by_any_control_is_masked_everywhere() {
    let dir = scratch("qa198");
    let store = AssetStore::open(dir.join("assets.sqlite"), AssetOptions::default())
        .await
        .unwrap();
    let m = JobManager::open(JobsConfig::default(), Some(store)).await;
    let mut events = m.subscribe();
    // OSC, DCS, charset, NUL, BS, C1 CSI, ZWSP, RLO; then a redrawn line.
    let cases = [
        ("osc", "\\033]0;x\\007"),
        ("dcs", "\\033Pq\\033\\\\"),
        ("charset", "\\033(B"),
        ("nul", "\\000"),
        ("bs", "\\010"),
        ("c1", "\\302\\233m"),
        ("zw", "\\342\\200\\213"),
        ("bidi", "\\342\\200\\256"),
        // QA-206: a raw 8-bit CSI (not UTF-8), a lone ESC.
        ("c1raw", "\\23331m"),
        ("c1lone", "\\233"),
        ("esc", "\\033"),
    ];
    let mut script = String::new();
    for (name, mid) in cases {
        script.push_str(&format!("printf '{name}: CaN{mid}aRy-Zx9-s3cr3t ok\\n'; "));
    }
    script.push_str("printf '\\rlive: CaNa\\342\\200\\213Ry-Zx9-s3cr3t'; sleep 0.4; echo");
    let mut req = request(sh(&script), &[]);
    req.meta.redactions = vec![Redaction {
        secret: "CaNaRy-Zx9-s3cr3t".into(),
        label: "alice-pw".into(),
    }];
    let id = m.submit(req).await.unwrap();
    let live = live_until_done(&mut events, id).await;
    finished(&m, id).await;
    let leaks = |text: &str| text.contains("Zx9") || text.contains("s3cr3t");
    for l in &live {
        assert!(!l.line.as_deref().is_some_and(leaks), "{l:?}");
    }
    assert!(
        live.iter()
            .any(|l| l.line.as_deref() == Some("live: «cred:alice-pw»")),
        "{live:?}"
    );
    let shown: Vec<String> = m
        .output(id)
        .await
        .unwrap()
        .lines
        .into_iter()
        .map(|l| l.text)
        .collect();
    for (name, _) in cases {
        let want = format!("{name}: «cred:alice-pw» ok");
        assert!(shown.contains(&want), "{want}: {shown:?}");
    }
    assert!(!shown.iter().any(|l| leaks(l)), "{shown:?}");
    let rec = m.record(id).await.unwrap();
    let raw = String::from_utf8_lossy(&rec.output).into_owned();
    assert!(!leaks(&raw), "{raw:?}");
    assert_eq!(
        raw.matches("«cred:alice-pw»").count(),
        cases.len() + 1,
        "{raw:?}"
    );
    assert!(
        !leaks(&format!("{:?}", rec.transcript)),
        "{:?}",
        rec.transcript
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// QA-400: one argument masking for every shown or stored form. An ffuf
/// job's `-b` cookie, `-d` body, joined `-H=Name: value` and URL query
/// key, and any tool's joined `--flag=value`, never appear in the display
/// command, the import command (Imports list), the stored argv, the
/// Output (the fake tool echoes its arguments) or the database file.
#[tokio::test]
async fn joined_and_ffuf_style_secrets_are_masked_everywhere() {
    const CANARY: &str = "QaCanary-400-zz";
    let dir = scratch("ffuf-canary");
    // A fake `ffuf`: the shell under that name, so the masking reads the
    // arguments as ffuf's (a link, not a fresh executable: no ETXTBSY).
    let ffuf = dir.join("ffuf");
    std::os::unix::fs::symlink("/bin/sh", &ffuf).unwrap();
    let cookie = format!("sid={CANARY}-b");
    let body = format!("user=a&pass={CANARY}-d");
    let joined = format!("-H=Proxy-Authorization: Basic {CANARY}-h");
    let url = format!("https://www.example/FUZZ?api_key={CANARY}-q&x=1");
    let quoted = format!("\\\"X-Auth-Token\\\": {CANARY}-t");
    let spec = CommandSpec::new(&ffuf).args([
        "-c",
        "for a in \"$@\"; do echo \"arg $a\"; done",
        "x",
        "-u",
        url.as_str(),
        "-b",
        cookie.as_str(),
        "-d",
        body.as_str(),
        joined.as_str(),
        "-H",
        quoted.as_str(),
        "-H",
        "X-Trace: 7",
    ]);
    let req = request(spec, &[]);
    let forms = [
        req.display_command(),
        req.import_command(),
        req.argv_redacted().join(" "),
    ];
    for f in &forms {
        assert!(!f.contains(CANARY), "{f}");
        assert!(f.contains("X-Trace: 7"), "{f}");
        assert!(f.contains("api_key=«redacted»&x=1"), "{f}");
    }
    // Any tool: a joined `--flag=value` reads as its value.
    let other = request(
        CommandSpec::new("curl").args([format!("--header=Private-Token: {CANARY}-o")]),
        &[],
    );
    assert!(!other.display_command().contains(CANARY));
    assert!(!other.argv_redacted().join(" ").contains(CANARY));

    let db = dir.join("assets.sqlite");
    let store = AssetStore::open(&db, AssetOptions::default())
        .await
        .unwrap();
    let m = JobManager::open(JobsConfig::default(), Some(store)).await;
    let id = m.submit(req).await.unwrap();
    let s = finished(&m, id).await;
    assert_eq!(s.state, JobState::Done, "{s:?}");
    assert!(!s.rerunnable);
    assert!(!s.display_command.contains(CANARY), "{}", s.display_command);
    let rec = m.record(id).await.unwrap();
    let argv = rec.argv_redacted.join(" ");
    assert!(!argv.contains(CANARY), "{argv}");
    let out = m.output(id).await.unwrap();
    let text: Vec<&str> = out.lines.iter().map(|l| l.text.as_str()).collect();
    assert!(text.iter().any(|l| l.starts_with("arg ")), "{text:?}");
    assert!(!text.iter().any(|l| l.contains(CANARY)), "{text:?}");
    let shown: Vec<&str> = rec.transcript.iter().map(|l| l.text.as_str()).collect();
    assert!(!shown.iter().any(|l| l.contains(CANARY)), "{shown:?}");
    assert!(m.shutdown(Duration::from_secs(5)).await);
    drop(m);
    let mut bytes = Vec::new();
    for entry in std::fs::read_dir(&dir).unwrap() {
        let p = entry.unwrap().path();
        if p != ffuf {
            bytes.extend(std::fs::read(p).unwrap_or_default());
        }
    }
    assert!(
        !bytes.windows(CANARY.len()).any(|w| w == CANARY.as_bytes()),
        "the secret is in the database file"
    );
    let _ = std::fs::remove_dir_all(dir);
}

// ---- QA-530: scope re-checked when a job starts, not only when queued ----------

/// A scope that starts allowing everything and can exclude hosts at
/// runtime (the user pressing `e` while jobs sit in the queue).
#[derive(Debug, Default)]
struct MutableScope {
    excluded: std::sync::Mutex<std::collections::HashSet<String>>,
}

impl MutableScope {
    fn exclude(&self, host: &str) {
        self.excluded
            .lock()
            .unwrap()
            .insert(host.to_ascii_lowercase());
    }
}

impl hexe_core::tools::TargetPolicy for MutableScope {
    fn check(&self, host: &str) -> Decision {
        if self
            .excluded
            .lock()
            .unwrap()
            .contains(&host.to_ascii_lowercase())
        {
            Decision::Denied
        } else {
            Decision::Allowed
        }
    }
}

/// A job that `touch`es `marker` once it is allowed to run; it waits for
/// `gate` so the test controls when the slot frees up.
fn marker_job(gate: &Path, marker: &Path, host: &str) -> JobRequest {
    request(
        sh(&format!(
            "while [ ! -f {g:?} ]; do sleep 0.02; done; touch {mk:?}",
            g = gate.display(),
            mk = marker.display()
        )),
        &[host],
    )
}

/// QA-530: a queued job (a batch run, or any single Tools job — the
/// manager treats them alike) whose host is excluded from scope while it
/// waits in the queue must not start; it fails, writes nothing, imports
/// nothing. A sibling whose host stays in scope still runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_queued_job_excluded_after_queueing_never_starts() {
    let dir = scratch("scope-start");
    let gate = dir.join("GATE");
    let m = JobManager::open(
        JobsConfig {
            max_concurrent: 1,
            kill_grace: Duration::from_millis(200),
            ..JobsConfig::default()
        },
        None,
    )
    .await;
    let scope = Arc::new(MutableScope::default());
    m.watch_scope(scope.clone());

    // One blocker holds the single slot; three runs queue behind it: two
    // on keep.test, one on drop.test (as a batch of ffuf would queue).
    let keep1 = dir.join("keep1");
    let keep2 = dir.join("keep2");
    let dropped = dir.join("dropped");
    let blocker = m
        .submit(marker_job(&gate, &dir.join("blk"), "block.test"))
        .await
        .unwrap();
    let a = m
        .submit(marker_job(&gate, &keep1, "keep.test"))
        .await
        .unwrap();
    let b = m
        .submit(marker_job(&gate, &dropped, "drop.test"))
        .await
        .unwrap();
    let c = m
        .submit(marker_job(&gate, &keep2, "keep.test"))
        .await
        .unwrap();

    // The user excludes drop.test while the jobs wait, then the slot frees.
    scope.exclude("drop.test");
    std::fs::write(&gate, b"go").unwrap();

    assert_eq!(finished(&m, blocker).await.state, JobState::Done);
    assert_eq!(finished(&m, a).await.state, JobState::Done);
    assert_eq!(finished(&m, c).await.state, JobState::Done);
    let bs = finished(&m, b).await;
    assert_eq!(bs.state, JobState::Failed, "{bs:?}");
    assert!(
        bs.error.as_deref().unwrap_or_default().contains("scope"),
        "{:?}",
        bs.error
    );
    assert!(keep1.exists() && keep2.exists(), "in-scope runs completed");
    assert!(!dropped.exists(), "the excluded run never executed");
    let _ = std::fs::remove_dir_all(dir);
}

/// A single queued job (not part of a batch) has the same protection.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_single_queued_job_excluded_after_queueing_never_starts() {
    let dir = scratch("scope-single");
    let gate = dir.join("GATE");
    let m = JobManager::open(
        JobsConfig {
            max_concurrent: 1,
            ..JobsConfig::default()
        },
        None,
    )
    .await;
    let scope = Arc::new(MutableScope::default());
    m.watch_scope(scope.clone());
    let marker = dir.join("ran");
    let blocker = m
        .submit(marker_job(&gate, &dir.join("blk"), "block.test"))
        .await
        .unwrap();
    let only = m
        .submit(marker_job(&gate, &marker, "gone.test"))
        .await
        .unwrap();
    scope.exclude("gone.test");
    std::fs::write(&gate, b"go").unwrap();
    assert_eq!(finished(&m, blocker).await.state, JobState::Done);
    let s = finished(&m, only).await;
    assert_eq!(s.state, JobState::Failed);
    assert!(s.error.as_deref().unwrap_or_default().contains("gone.test"));
    assert!(!marker.exists());
    let _ = std::fs::remove_dir_all(dir);
}

/// A queued job whose host stays in scope runs normally (the re-check
/// does not block the common case).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_queued_job_that_stays_in_scope_runs_normally() {
    let dir = scratch("scope-ok");
    let gate = dir.join("GATE");
    let m = JobManager::open(
        JobsConfig {
            max_concurrent: 1,
            ..JobsConfig::default()
        },
        None,
    )
    .await;
    m.watch_scope(Arc::new(MutableScope::default()));
    let marker = dir.join("ran");
    let blocker = m
        .submit(marker_job(&gate, &dir.join("blk"), "block.test"))
        .await
        .unwrap();
    let job = m
        .submit(marker_job(&gate, &marker, "ok.test"))
        .await
        .unwrap();
    std::fs::write(&gate, b"go").unwrap();
    assert_eq!(finished(&m, blocker).await.state, JobState::Done);
    assert_eq!(finished(&m, job).await.state, JobState::Done);
    assert!(marker.exists());
    let _ = std::fs::remove_dir_all(dir);
}

/// A `[tools.<id>]` tool that reads one host per line.
fn line_tool() -> GenericTool {
    GenericTool::new(
        "lines",
        GenericToolConfig {
            name: None,
            binary: "sh".into(),
            args: vec!["{target}".into()],
            output: OutputFormat::Lines,
            finding: DiscoveryKind::Host,
            field: None,
            install_hint: None,
            version_args: None,
        },
    )
    .unwrap()
}

/// CRASHTOOLS-1: a run with more results than are kept says so in its own
/// output, with how many lines were left out, also when the stored output
/// is full. A list of hosts stays nothing for the Map.
#[tokio::test]
async fn a_run_over_the_result_cap_says_what_was_left_out() {
    let dir = scratch("result-cap");
    let store = AssetStore::open(dir.join("assets.sqlite"), AssetOptions::default())
        .await
        .unwrap();
    let m = JobManager::open(
        JobsConfig {
            transcript_cap: 64 * 1024,
            ..JobsConfig::default()
        },
        Some(store),
    )
    .await;
    let script = format!(
        "i=0; while [ $i -lt {} ]; do echo h$i.example; i=$((i+1)); done",
        MAX_LINE_RESULTS + 7
    );
    let mut req = request(sh(&script), &["example"]);
    req.meta.parser = Some(Arc::new(line_tool()));
    let id = m.submit(req).await.unwrap();
    let s = finished(&m, id).await;
    assert_eq!((s.state, s.results), (JobState::Done, MAX_LINE_RESULTS));
    let rec = m.record(id).await.unwrap();
    let note = "Results cut: the first 10000 kept, 7 lines left out";
    assert!(rec
        .transcript
        .iter()
        .any(|l| l.stream == Stream::Info && l.text == note));
    assert!(m.file_in_map(id).await.unwrap().is_none());
    let _ = std::fs::remove_dir_all(dir);
}

/// CRASHTOOLS-6: output that was cut (here at the capture cap; a timeout or
/// a cancel does the same) may end inside a line, and half a host name is
/// another host.
#[tokio::test]
async fn the_cut_off_last_line_is_not_a_result() {
    let dir = scratch("cut-line");
    let store = AssetStore::open(dir.join("assets.sqlite"), AssetOptions::default())
        .await
        .unwrap();
    let m = JobManager::open(
        JobsConfig {
            output_cap: 24,
            ..JobsConfig::default()
        },
        Some(store),
    )
    .await;
    // The third name is cut to `c.ex` by the 24-byte cap.
    let mut req = request(
        sh("printf 'a.example\\nb.example\\nc.example\\n'"),
        &["example"],
    );
    req.meta.parser = Some(Arc::new(line_tool()));
    let id = m.submit(req).await.unwrap();
    assert!(finished(&m, id).await.truncated);
    let parsed = m.record(id).await.unwrap().parsed;
    assert!(parsed.contains(&Discovery::host_from("b.example")));
    assert!(
        !parsed.contains(&Discovery::host_from("c.ex")),
        "{parsed:?}"
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// What a tool was given: its arguments and the files they name, told before
/// it starts and held until it is over.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_watch_sees_what_a_tool_was_given() {
    use std::any::Any;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Seen(Mutex<Vec<Vec<u8>>>, Arc<()>);
    impl hexe_core::net::SendObserver for Seen {
        fn sending(&self, given: &[u8]) -> Option<Arc<dyn Any + Send + Sync>> {
            self.0.lock().unwrap().push(given.to_vec());
            Some(self.1.clone())
        }
    }

    let dir = scratch("given");
    let list = dir.join("list.txt");
    std::fs::write(&list, "in-the-file\n").unwrap();
    let m = JobManager::open(JobsConfig::default(), None).await;
    let seen = Arc::new(Seen::default());
    m.watch_given(hexe_core::net::SendWatch::new(seen.clone()));
    let spec = sh("echo in-the-argument").arg(format!("{}:FUZZ", list.display()));
    let id = m.submit(request(spec, &["h.test"])).await.unwrap();
    assert_eq!(finished(&m, id).await.state, JobState::Done);
    let given = seen.0.lock().unwrap().clone();
    assert_eq!(given.len(), 1);
    let text = String::from_utf8_lossy(&given[0]).into_owned();
    assert!(text.contains("in-the-argument"), "{text}");
    assert!(text.contains("in-the-file"), "{text}");
    std::fs::remove_file(&list).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}
