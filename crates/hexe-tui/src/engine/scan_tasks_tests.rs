//! Scan tasks (Q5) against a real engine and a loopback origin: a task keeps
//! what it ran, Rerun / Rerun with changes start the same path again, the
//! check file is never edited, the edited target is scope-checked before
//! anything is sent, and the tasks survive an engine restart.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hexe_core::http::{HttpMessage, Span};
use hexe_core::insertion::InsertionPoint;
use hexe_core::net::{Scheme, Target};
use hexe_core::scanner::{RunOverrides, ScanId, ScanTask, TaskState};
use hexe_core::scope::{Scope, ScopeRule};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::{EngineNotice, RequestId, ScanRequest, ScanUpdate};
use crate::testkit::engine::{RealEngine, WAIT};

/// A loopback origin answering `200 ok`; records every request head.
async fn origin() -> (u16, Arc<AtomicUsize>, Arc<Mutex<Vec<Vec<u8>>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let hits = Arc::new(AtomicUsize::new(0));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (h, s) = (hits.clone(), seen.clone());
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let (h, s) = (h.clone(), s.clone());
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 1024];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match sock.read(&mut chunk).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(chunk.get(..n).unwrap_or_default()),
                    }
                }
                h.fetch_add(1, Ordering::SeqCst);
                s.lock().expect("lock").push(buf);
                let _ = sock
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    )
                    .await;
            });
        }
    });
    (port, hits, seen)
}

fn request(port: u16, check: hexe_core::scanner::Check) -> ScanRequest {
    let msg = HttpMessage::request(b"GET /x?q=abc HTTP/1.1\r\nHost: t.test\r\n\r\n".to_vec());
    let point = InsertionPoint::from_selection(&msg, Span::new(9, 12)).expect("point");
    ScanRequest::new(
        Target::new(Scheme::Http, "127.0.0.1", port),
        msg,
        point,
        check,
    )
}

fn scope_port(rig: &RealEngine, port: u16) {
    let rule = ScopeRule::host("127.0.0.1")
        .expect("rule")
        .with_ports(&port.to_string())
        .expect("ports");
    rig.engine.handle().scope().set(Scope::new().include(rule));
}

/// Runs the registry's `reflected-input` on `param.value q` at `port`,
/// shaped by `f`, and returns its final task snapshot.
async fn run_with(
    rig: &mut RealEngine,
    port: u16,
    f: impl FnOnce(ScanRequest) -> ScanRequest,
) -> ScanTask {
    let req = f(request(port, reflected(rig)));
    run(rig, req).await
}

/// Runs `req` and returns its final task snapshot.
async fn run(rig: &mut RealEngine, req: ScanRequest) -> ScanTask {
    let id = rig.engine.handle().scan_quick(req);
    wait_task_end(rig, id).await
}

async fn wait_task_end(rig: &mut RealEngine, id: RequestId) -> ScanTask {
    let deadline = tokio::time::Instant::now() + WAIT;
    let mut last: Option<ScanTask> = None;
    loop {
        let n = match tokio::time::timeout_at(deadline, rig.rx.recv()).await {
            Ok(Some(n)) => n,
            Ok(None) => panic!("channel closed"),
            Err(_) => panic!("scan {id} never ended"),
        };
        if let EngineNotice::Scan { scan, update } = n {
            if scan != id {
                continue;
            }
            match update {
                ScanUpdate::Task(t) => last = Some(*t),
                ScanUpdate::Ended { .. } | ScanUpdate::Rejected(_) => {
                    return last.expect("a task snapshot before the end");
                }
                _ => {}
            }
        }
    }
}

fn reflected(rig: &RealEngine) -> hexe_core::scanner::Check {
    rig.engine
        .handle()
        .scanner_registry()
        .get("reflected-input")
        .cloned()
        .expect("check")
}

async fn wait_registry(rig: &RealEngine) {
    let deadline = tokio::time::Instant::now() + WAIT;
    while rig.engine.handle().scanner_registry().is_empty() {
        assert!(tokio::time::Instant::now() < deadline, "no checks");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// Acceptance 8: a finished scan reruns as it was and with another
/// `max_requests`; the check file is byte-identical (and untouched) after;
/// all three tasks are listed, the reruns naming their parent; after an
/// engine restart on the same project the tasks are still there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn acceptance_8_rerun_as_it_was_and_with_changes_survives_a_restart() {
    let (port, hits, _) = origin().await;
    let rig = RealEngine::start().await;
    // A project `checks/` copy of the check, loaded over the built-in.
    let project = super::DataPaths::under(rig.dir.path()).project_dir;
    let checks = project.join("checks");
    std::fs::create_dir_all(&checks).expect("mkdir");
    let file = checks.join("reflected-probe.toml");
    let source = hexe_core::scanner::builtin_check_files()
        .iter()
        .find(|(n, _)| *n == "reflected-probe.toml")
        .map(|(_, s)| *s)
        .expect("builtin");
    std::fs::write(&file, source).expect("write");
    let mtime = std::fs::metadata(&file)
        .and_then(|m| m.modified())
        .expect("mtime");
    let mut rig = rig.restart().await;
    wait_registry(&rig).await;
    scope_port(&rig, port);

    let first = run_with(&mut rig, port, |r| r).await;
    assert!(first.state.finished(), "{:?}", first.state);
    assert_eq!(first.number, 1);
    assert_eq!(first.budget, 40);
    let sent_first = hits.load(Ordering::SeqCst);
    assert!(sent_first > 0 && first.requests_sent == sent_first);

    // Rerun as it was: the same spec, a new task naming its parent.
    let again = ScanRequest::rerun((*first.spec).clone(), first.id.clone());
    let second = run(&mut rig, again).await;
    assert_eq!(second.parent.as_ref().map(|p| p.number), Some(1));
    assert_ne!(second.id, first.id, "a fresh scan id");
    assert_eq!(second.requests_sent, first.requests_sent);

    // Rerun with another max_requests.
    let mut spec = (*first.spec).clone();
    spec.overrides = RunOverrides {
        max_requests: Some(5),
        ..RunOverrides::default()
    };
    let third = run(&mut rig, ScanRequest::rerun(spec, first.id.clone())).await;
    assert!(third.requests_sent <= 5, "{}", third.requests_sent);
    assert_eq!(third.budget, 5);
    assert_eq!(
        third.parent.as_ref().map(|p| p.id.clone()),
        Some(first.id.clone())
    );

    let tasks = rig.engine.handle().scan_tasks();
    assert_eq!(tasks.len(), 3);
    // The check file is byte-identical and was not rewritten.
    assert_eq!(std::fs::read_to_string(&file).expect("read"), source);
    let after = std::fs::metadata(&file)
        .and_then(|m| m.modified())
        .expect("mtime");
    assert_eq!(mtime, after);
    // The registry's check kept its own budget.
    assert_eq!(reflected(&rig).run_config().max_requests, 40);

    // Every row of the first run carries its session id, apart from the rerun.
    let store = rig.engine.handle().history().cloned().expect("store");
    let q = hexe_core::history::HistoryQuery {
        session_id: Some(first.id.session()),
        ..hexe_core::history::HistoryQuery::default()
    };
    let rows = store.query(q).await.expect("query");
    assert_eq!(rows.len(), first.requests_sent);

    // Restart: the tasks are still there, in order, with their parents.
    let mut rig = rig.restart().await;
    let loaded = rig
        .wait_for("stored scan tasks", |n| {
            matches!(n, EngineNotice::ScanTasks(_))
        })
        .await;
    let EngineNotice::ScanTasks(back) = loaded else {
        unreachable!()
    };
    assert_eq!(back.len(), 3);
    assert_eq!(back[0].id, first.id);
    assert_eq!(back[2].parent.as_ref().map(|p| p.number), Some(1));
    assert_eq!(back[2].spec.overrides.max_requests, Some(5));
    assert!(back.iter().all(|t| t.state.finished()));
    // The next task's number follows the stored ones.
    wait_registry(&rig).await;
    scope_port(&rig, port);
    let fourth = run_with(&mut rig, port, |r| r).await;
    assert_eq!(fourth.number, 4);
    rig.shutdown(Duration::from_secs(3)).await;
}

/// A loopback origin echoing the (percent-decoded) `q` query value into an
/// HTML page: `reflected-input` fires on it.
async fn echo_origin() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("addr").port();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 1024];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match sock.read(&mut chunk).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(chunk.get(..n).unwrap_or_default()),
                    }
                }
                let head = String::from_utf8_lossy(&buf).into_owned();
                let target = head.split(' ').nth(1).unwrap_or_default();
                let q = target
                    .split_once("q=")
                    .map(|(_, v)| v.split('&').next().unwrap_or_default())
                    .unwrap_or_default();
                let body = format!(
                    "<html><body><p>You searched for {}</p></body></html>",
                    decode(q)
                );
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(reply.as_bytes()).await;
            });
        }
    });
    port
}

/// `%XX` and `+` decoding, lossy.
fn decode(v: &str) -> String {
    let b = v.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                let hex = std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("");
                match u8::from_str_radix(hex, 16) {
                    Ok(x) => {
                        out.push(x);
                        i += 3;
                        continue;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            b'+' => out.push(b' '),
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// SC1 review R3: the engine's scan path records every issue into the
/// project's `IssueBook`, persisted with the scan tasks. Two quick scans of
/// the same flaw are one key with two occurrences, and the book survives an
/// engine restart (a reload of the scan tasks).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn quick_scan_issues_are_booked_once_per_flaw_and_survive_a_restart() {
    let port = echo_origin().await;
    let mut rig = RealEngine::start().await;
    wait_registry(&rig).await;
    scope_port(&rig, port);

    let first = run_with(&mut rig, port, |r| r).await;
    assert!(
        matches!(first.state, TaskState::Matched),
        "{:?}",
        first.state
    );
    assert_eq!(first.issues, 1, "reflected-input stops on its first issue");
    let book = rig.engine.handle().scan_issue_book();
    assert_eq!(book.len(), 1, "the issue is booked: {:?}", book.entries());
    let key = book.entries()[0].key.clone();
    assert_eq!(key.check_id, "reflected-input");
    assert_eq!(key.port, port);
    assert_eq!(book.entries()[0].occurrences, 1);

    // The same flaw again: one key, two occurrences.
    let second = run_with(&mut rig, port, |r| r).await;
    assert!(
        matches!(second.state, TaskState::Matched),
        "{:?}",
        second.state
    );
    let book = rig.engine.handle().scan_issue_book();
    assert_eq!(
        book.len(),
        1,
        "a repeat is not a new issue: {:?}",
        book.entries()
    );
    assert_eq!(book.entries()[0].key, key);
    assert_eq!(book.entries()[0].occurrences, 2);

    // Reload: the book comes back with the tasks.
    let mut rig = rig.restart().await;
    rig.wait_for("stored scan tasks", |n| {
        matches!(n, EngineNotice::ScanTasks(_))
    })
    .await;
    let book = rig.engine.handle().scan_issue_book();
    assert_eq!(
        book.len(),
        1,
        "the book survives a restart: {:?}",
        book.entries()
    );
    assert_eq!(book.entries()[0].key, key);
    assert_eq!(book.entries()[0].occurrences, 2);
    rig.shutdown(Duration::from_secs(3)).await;
}

/// A deterministic run (no calibration canaries) sends the same probes again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_rerun_reproduces_the_same_probes() {
    let (port, _, seen) = origin().await;
    let mut rig = RealEngine::start().await;
    scope_port(&rig, port);
    let off = RunOverrides {
        calibrate: Some(false),
        ..RunOverrides::default()
    };
    let first = run_with(&mut rig, port, |r| r.with_overrides(off)).await;
    let a: Vec<Vec<u8>> = std::mem::take(&mut *seen.lock().expect("lock"));
    let _ = run(
        &mut rig,
        ScanRequest::rerun((*first.spec).clone(), first.id.clone()),
    )
    .await;
    let b: Vec<Vec<u8>> = std::mem::take(&mut *seen.lock().expect("lock"));
    assert!(!a.is_empty());
    assert_eq!(a, b, "the same probe bytes, in order");
    rig.shutdown(Duration::from_secs(3)).await;
}

/// The stored copy is what a rerun sends, even after its history row is gone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_rerun_uses_the_kept_copy_when_the_row_is_deleted() {
    let (port, _, seen) = origin().await;
    let mut rig = RealEngine::start().await;
    scope_port(&rig, port);
    let first = run_with(&mut rig, port, |r| r.with_base_row(Some(987_654))).await;
    assert_eq!(first.spec.base_row, Some(987_654));
    seen.lock().expect("lock").clear();
    // Row 987654 never existed (as good as deleted): the copy is used.
    let second = run(
        &mut rig,
        ScanRequest::rerun((*first.spec).clone(), first.id.clone()),
    )
    .await;
    assert!(second.requests_sent > 0);
    let probes = seen.lock().expect("lock").clone();
    assert!(
        probes.iter().all(|p| p.starts_with(b"GET /x?q=")),
        "{probes:?}"
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

/// An edited target outside the scope is refused before anything is sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_out_of_scope_edited_target_sends_nothing() {
    let (port, _, _) = origin().await;
    let (other, other_hits, _) = origin().await;
    let mut rig = RealEngine::start().await;
    scope_port(&rig, port);
    let first = run_with(&mut rig, port, |r| r).await;
    let mut spec = (*first.spec).clone();
    spec.target = Target::new(Scheme::Http, "127.0.0.1", other);
    assert!(!spec.in_scope(&rig.engine.handle().scope().get()));
    let refused = run(&mut rig, ScanRequest::rerun(spec, first.id.clone())).await;
    assert!(
        matches!(&refused.state, TaskState::Rejected { reason } if reason.contains("scope")),
        "{:?}",
        refused.state
    );
    assert_eq!(refused.requests_sent, 0);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(other_hits.load(Ordering::SeqCst), 0, "the sink saw nothing");
    rig.shutdown(Duration::from_secs(3)).await;
}

/// Scope removed between the run and the rerun: refused, nothing sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_rerun_rechecks_the_scope_as_it_is_now() {
    let (port, hits, _) = origin().await;
    let mut rig = RealEngine::start().await;
    scope_port(&rig, port);
    let first = run_with(&mut rig, port, |r| r).await;
    let before = hits.load(Ordering::SeqCst);
    rig.engine.handle().scope().set(Scope::new());
    let second = run(
        &mut rig,
        ScanRequest::rerun((*first.spec).clone(), first.id.clone()),
    )
    .await;
    assert!(matches!(second.state, TaskState::Rejected { .. }));
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(hits.load(Ordering::SeqCst), before);
    rig.shutdown(Duration::from_secs(3)).await;
}

/// An invalid override is refused before anything is sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_invalid_override_is_refused() {
    let (port, hits, _) = origin().await;
    let mut rig = RealEngine::start().await;
    scope_port(&rig, port);
    let bad = RunOverrides {
        max_requests: Some(0),
        ..RunOverrides::default()
    };
    let t = run_with(&mut rig, port, |r| r.with_overrides(bad)).await;
    assert!(matches!(&t.state, TaskState::Rejected { reason } if reason.contains("1 to")));
    assert_eq!(hits.load(Ordering::SeqCst), 0);
    rig.shutdown(Duration::from_secs(3)).await;
}

/// Clear finished drops finished tasks from the project's list.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn clear_finished_empties_the_stored_list() {
    let (port, _, _) = origin().await;
    let mut rig = RealEngine::start().await;
    scope_port(&rig, port);
    let _ = run_with(&mut rig, port, |r| r).await;
    rig.engine.handle().scan_tasks_clear_finished();
    assert!(rig.engine.handle().scan_tasks().is_empty());
    let mut rig = rig.restart().await;
    wait_registry(&rig).await;
    // Nothing stored: no ScanTasks notice is owed; the list is empty.
    tokio::time::sleep(Duration::from_millis(200)).await;
    while let Ok(n) = rig.rx.try_recv() {
        assert!(!matches!(n, EngineNotice::ScanTasks(_)), "{n:?}");
    }
    assert!(rig.engine.handle().scan_tasks().is_empty());
    rig.shutdown(Duration::from_secs(3)).await;
}

/// The rerun form's choices come back off the UI thread.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn form_options_list_the_points_on_the_base_request() {
    let (port, _, _) = origin().await;
    let mut rig = RealEngine::start().await;
    scope_port(&rig, port);
    let first = run_with(&mut rig, port, |r| r).await;
    let id = rig.engine.handle().scan_form_options(first.spec.clone());
    let n = rig
        .wait_for(
            "form options",
            |n| matches!(n, EngineNotice::ScanForm { request, .. } if *request == id),
        )
        .await;
    let EngineNotice::ScanForm { options, .. } = n else {
        unreachable!()
    };
    assert!(options.points.iter().any(|p| p.name == "q"));
    assert!(options.points.iter().any(|p| p.name == "Host"));
    rig.shutdown(Duration::from_secs(3)).await;
}

/// The Apprentice gains no overrides: `run_check` takes exactly its three
/// arguments and refuses anything else.
#[test]
fn the_apprentice_run_check_has_no_override_fields() {
    use hexe_core::apprentice::tools::RunCheckArgs;
    let ok: Result<RunCheckArgs, _> = serde_json::from_value(serde_json::json!({
        "request_id": 1, "check_id": "reflected-input", "point": "q"
    }));
    assert!(ok.is_ok());
    let with: Result<RunCheckArgs, _> = serde_json::from_value(serde_json::json!({
        "request_id": 1, "check_id": "reflected-input", "max_requests": 900
    }));
    // Either refused or the field is simply not there: no way to pass it on.
    if let Ok(args) = with {
        let text = format!("{args:?}");
        assert!(!text.contains("900"), "{text}");
    }
    // The advertised schema has exactly these properties and refuses any
    // other. QA-2641: SC5 adds `params` (scan-time check parameters, not a
    // run override; the plan asks the Apprentice to pass them).
    let def = hexe_core::apprentice::tools::tool_in_tier(
        "run_check",
        hexe_core::apprentice::tier::Tier::Send,
    )
    .expect("tier 2 tool");
    let schema = (def.schema)();
    let mut props: Vec<&String> = schema["properties"]
        .as_object()
        .expect("properties")
        .keys()
        .collect();
    props.sort_unstable();
    assert_eq!(props, ["check_id", "params", "point", "request_id"]);
    assert_eq!(schema["additionalProperties"], serde_json::json!(false));
    let _ = ScanId::generate();
}

/// QA-1740: a crafted `<project>/scanner/tasks.jsonl` is data, never a send.
/// Loading it starts nothing (a `running` task loads `interrupted`, sink 0);
/// a task whose target points out of scope reruns as a refusal with zero
/// requests; an over-ceiling `max_requests` line is skipped; a stored check
/// marked intrusive (its digest recomputed, so it recompiles) is refused at
/// rerun time while intrusive checks are off.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_crafted_task_file_cannot_send_out_of_scope_or_auto_start() {
    use serde_json::Value;
    let (port, _, _) = origin().await;
    let (sink, sink_hits, _) = origin().await;
    let mut rig = RealEngine::start().await;
    scope_port(&rig, port);
    let first = run_with(&mut rig, port, |r| r).await;
    assert!(first.requests_sent > 0);

    let RealEngine { engine, dir, .. } = rig;
    engine.shutdown(Duration::from_secs(3)).await;
    let path = super::DataPaths::under(dir.path())
        .project_dir
        .join(super::scanner::TASKS_FILE);
    let text = std::fs::read_to_string(&path).expect("tasks.jsonl");
    let line: Value = serde_json::from_str(text.lines().next().expect("a line")).expect("json");

    // 1. Target at the sink (out of scope), marked running.
    let mut elsewhere = line.clone();
    elsewhere["id"] = "q-craftedSink1".into();
    elsewhere["number"] = 7.into();
    elsewhere["target"]["port"] = sink.into();
    elsewhere["state"] = serde_json::json!({ "kind": "running" });
    // 2. A budget past the ceiling: skipped whole.
    let mut huge = line.clone();
    huge["id"] = "q-craftedHuge1".into();
    huge["number"] = 8.into();
    huge["overrides"] = serde_json::json!({ "max_requests": 1_000_000 });
    // 3. The stored check rewritten as intrusive, digest made consistent.
    let mut intrusive = line.clone();
    intrusive["id"] = "q-craftedIntr1".into();
    intrusive["number"] = 9.into();
    let src = line["check"]["source"].as_str().expect("source").to_owned();
    let evil = src.replacen("[check]\n", "[check]\nclass = \"intrusive\"\n", 1);
    let compiled = hexe_core::scanner::Check::from_stored(&evil, None, None).expect("compiles");
    assert!(compiled.is_intrusive());
    let digest: String = compiled
        .source_digest()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    intrusive["check"]["source"] = evil.into();
    intrusive["check"]["digest"] = digest.into();
    // 4. A check body that differs from its recorded digest, at the sink.
    let mut tampered = line.clone();
    tampered["id"] = "q-craftedTamp1".into();
    tampered["number"] = 10.into();
    tampered["check"]["source"] = src.replace("hexeR3Fl3ct0rZ9", "hexeTampered00").into();
    tampered["target"]["port"] = sink.into();

    let mut out = String::new();
    for v in [&elsewhere, &huge, &intrusive, &tampered] {
        out.push_str(&serde_json::to_string(v).expect("json"));
        out.push('\n');
    }
    std::fs::write(&path, out).expect("write crafted");

    let (tx, rx) = super::notice::channel(super::notice::UI_CHANNEL_CAPACITY);
    let engine = super::Engine::start(RealEngine::options(dir.path()), tx)
        .await
        .expect("restart");
    let mut rig = RealEngine {
        engine,
        rx,
        dir,
        seen: Vec::new(),
    };
    let loaded = rig
        .wait_for("stored scan tasks", |n| {
            matches!(n, EngineNotice::ScanTasks(_))
        })
        .await;
    let EngineNotice::ScanTasks(back) = loaded else {
        unreachable!()
    };
    let ids: Vec<&str> = back.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, ["q-craftedSink1", "q-craftedIntr1", "q-craftedTamp1"]);
    assert_eq!(back[0].state, TaskState::Interrupted, "never running");
    assert!(
        back[2].spec.check.is_none(),
        "digest mismatch drops the check"
    );
    wait_registry(&rig).await;
    scope_port(&rig, port);
    // Nothing started on load.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(sink_hits.load(Ordering::SeqCst), 0);
    assert_eq!(rig.engine.handle().scans_running(), 0);

    // Rerunning the out-of-scope task: refused, nothing sent.
    let t = run(
        &mut rig,
        ScanRequest::rerun((*back[0].spec).clone(), back[0].id.clone()),
    )
    .await;
    assert!(
        matches!(&t.state, TaskState::Rejected { reason } if reason.contains("scope")),
        "{:?}",
        t.state
    );
    // Rerunning the stored intrusive check: refused by the gate.
    let t = run(
        &mut rig,
        ScanRequest::rerun((*back[1].spec).clone(), back[1].id.clone()),
    )
    .await;
    assert!(
        matches!(&t.state, TaskState::Rejected { reason } if reason.contains("Intrusive")),
        "{:?}",
        t.state
    );
    assert_eq!(t.requests_sent, 0);
    // The tampered one has no check: as the UI does, the registry's check
    // of that id runs — still at the sink, so still refused by scope.
    let mut spec = (*back[2].spec).clone();
    spec.set_check(reflected(&rig));
    let t = run(&mut rig, ScanRequest::rerun(spec, back[2].id.clone())).await;
    assert!(
        matches!(&t.state, TaskState::Rejected { .. }),
        "{:?}",
        t.state
    );
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(sink_hits.load(Ordering::SeqCst), 0, "the sink saw nothing");
    rig.shutdown(Duration::from_secs(3)).await;
}

/// A loopback origin that reads a whole request (head and `Content-Length`
/// body) before answering, recording each request line.
async fn body_origin() -> (u16, Arc<Mutex<Vec<Vec<u8>>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s = seen.clone();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let s = s.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = vec![0u8; 64 * 1024];
                let mut need: Option<usize> = None;
                loop {
                    if need.is_none() {
                        if let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            let head = String::from_utf8_lossy(&buf[..end]).to_ascii_lowercase();
                            let len = head
                                .lines()
                                .find_map(|l| l.strip_prefix("content-length:"))
                                .and_then(|v| v.trim().parse::<usize>().ok())
                                .unwrap_or(0);
                            need = Some(end + 4 + len);
                        }
                    }
                    if need.is_some_and(|n| buf.len() >= n) {
                        break;
                    }
                    match sock.read(&mut chunk).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(chunk.get(..n).unwrap_or_default()),
                    }
                }
                let line = buf
                    .split(|b| *b == b'\r')
                    .next()
                    .unwrap_or_default()
                    .to_vec();
                s.lock().expect("lock").push(line);
                let _ = sock
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    )
                    .await;
            });
        }
    });
    (port, seen)
}

/// QA-1745: a request over the 1 MiB cap is not kept with the task, in
/// memory either; this run uses the caller's copy, a rerun reads the task's
/// history row, and without a row (or with one that is gone) the rerun is
/// refused with the reason and sends nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_over_cap_request_reruns_from_its_history_row() {
    use hexe_core::history::{NewEntry, ToolSource};
    let (port, seen) = body_origin().await;
    let mut rig = RealEngine::start().await;
    scope_port(&rig, port);
    let body = hexe_core::scanner::task::MAX_STORED_BASE;
    let mut raw =
        format!("POST /x?q=abc HTTP/1.1\r\nHost: t.test\r\nContent-Length: {body}\r\n\r\n")
            .into_bytes();
    raw.resize(raw.len() + body, b'a');
    let big = HttpMessage::request(raw);
    let target = Target::new(Scheme::Http, "127.0.0.1", port);
    let row = rig
        .engine
        .handle()
        .history()
        .expect("history")
        .insert(vec![NewEntry::new(
            ToolSource::Proxy,
            target.clone(),
            big.clone(),
            None,
        )])
        .await
        .expect("insert")[0]
        .id;
    let point = InsertionPoint::from_selection(&big, Span::new(10, 13)).expect("point");
    let few = RunOverrides {
        calibrate: Some(false),
        max_requests: Some(3),
        ..RunOverrides::default()
    };
    let req = ScanRequest::new(target, big, point, reflected(&rig))
        .with_base_row(Some(row.0))
        .with_overrides(few);
    let first = run(&mut rig, req).await;
    assert!(first.spec.base.is_none(), "not kept with the task");
    assert!(
        rig.engine.handle().scan_tasks()[0].spec.base.is_none(),
        "nor in the engine's book"
    );
    assert!(first.requests_sent > 0, "{:?}", first.state);
    seen.lock().expect("lock").clear();

    let second = run(
        &mut rig,
        ScanRequest::rerun((*first.spec).clone(), first.id.clone()),
    )
    .await;
    assert!(second.requests_sent > 0, "{:?}", second.state);
    let probes = seen.lock().expect("lock").clone();
    assert!(
        !probes.is_empty() && probes.iter().all(|p| p.starts_with(b"POST /x?q=")),
        "{probes:?}"
    );

    seen.lock().expect("lock").clear();
    for (base_row, why) in [(None, "no history row"), (Some(987_654), "#987654 is gone")] {
        let mut spec = (*first.spec).clone();
        spec.base_row = base_row;
        let t = run(&mut rig, ScanRequest::rerun(spec, first.id.clone())).await;
        assert!(
            matches!(&t.state, TaskState::Rejected { reason } if reason.contains(why)),
            "{:?}",
            t.state
        );
        assert_eq!(t.requests_sent, 0);
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(seen.lock().expect("lock").is_empty(), "nothing was sent");
    rig.shutdown(Duration::from_secs(3)).await;
}

/// NODASHBOARD-5: what waits is counted only once the stored scans are
/// read, so a scan the last end stopped is never missed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_waits_is_counted_after_the_stored_scans_are_read() {
    use hexe_core::scanner::ScanSpec;
    use hexe_core::waiting::LastSession;

    let mut rig = RealEngine::start().await;
    let check = reflected(&rig);
    let handle = rig.engine.handle();
    let slot = handle.inner.scan_tasks.clone();
    slot.wait_loaded().await;
    slot.set_loaded(false);
    let request = handle.waiting(super::waiting::WaitingQuery {
        last: LastSession {
            opened_ms: 500,
            closed_ms: 0,
            now_ms: 2_000,
        },
        ..Default::default()
    });
    let reply = |n: &EngineNotice| matches!(n, EngineNotice::Waiting { .. });
    let early = tokio::time::timeout(Duration::from_millis(300), rig.wait_for("early", reply));
    assert!(early.await.is_err(), "answered before the scans were read");

    let msg = HttpMessage::request(b"GET /x?q=abc HTTP/1.1\r\nHost: t.test\r\n\r\n".to_vec());
    let point = InsertionPoint::from_selection(&msg, Span::new(9, 12)).expect("point");
    let target = Target::new(Scheme::Http, "127.0.0.1", 9);
    slot.change(|book| {
        book.create(ScanSpec::new(target, msg, point, check), None, 1_000);
        book.interrupt_running(1_500);
    });
    slot.set_loaded(true);
    let got = rig.wait_for("what waits", reply).await;
    let EngineNotice::Waiting {
        request: id,
        result,
    } = got
    else {
        unreachable!()
    };
    assert_eq!(id, request);
    assert_eq!((result.jobs.count, result.stopped.scans.count), (1, 1));
    rig.shutdown(Duration::from_secs(10)).await;
}
