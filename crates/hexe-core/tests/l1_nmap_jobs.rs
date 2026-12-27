//! L1: nmap jobs feed Target › Services (their XML goes through the
//! asset import as `job #N nmap`), and L4's ffuf hit tally.
//!
//! Safety: the "tools" are `cat` and `sh -c printf` printing fixtures;
//! no real nmap or ffuf is ever started and nothing touches the network.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)] // test code: failures should be loud

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use hexe_core::assets::{AssetOptions, AssetStore, ImportOutcome, Tunnel};
use hexe_core::jobs::{
    JobEvent, JobId, JobImport, JobManager, JobMeta, JobRequest, JobScope, JobState, JobSummary,
    JobsConfig,
};
use hexe_core::tools::{CommandSpec, Discovery, Ffuf, Nmap};
use tokio::sync::broadcast;

const LIMIT: Duration = Duration::from_secs(30);
const SCAN1: &str = "tests/fixtures/assets/scan1.xml";

fn fixture(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(rel)
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "hexe-l1-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A job that prints `file` the way `nmap -oX -` prints its report.
fn nmap_job(file: &Path) -> JobRequest {
    let spec = CommandSpec::new("cat").arg(file.to_str().unwrap());
    let mut req = JobRequest::new(
        spec,
        JobMeta::new(
            "nmap",
            "nmap: top 1000 ports",
            "192.0.2.10",
            vec!["192.0.2.10".to_owned()],
            JobScope::allowed(),
        ),
    );
    req.meta.parser = Some(Arc::new(Nmap));
    req
}

/// Waits for job `id`'s import and its final row, in that order.
async fn import_then_done(
    events: &mut broadcast::Receiver<JobEvent>,
    id: JobId,
) -> (Result<ImportOutcome, String>, JobSummary) {
    let start = Instant::now();
    let mut import = None;
    loop {
        let left = LIMIT.saturating_sub(start.elapsed());
        let ev = tokio::time::timeout(left, events.recv())
            .await
            .expect("job did not finish")
            .unwrap();
        match ev {
            JobEvent::Imported { id: j, result } if j == id => import = Some(result),
            JobEvent::Changed(s) if s.id == id && s.state.is_finished() => {
                let import = import.expect("the import comes before the final row");
                return (import, *s);
            }
            _ => {}
        }
    }
}

async fn open(dir: &Path) -> (AssetStore, JobManager) {
    let store = AssetStore::open(dir.join("assets.sqlite"), AssetOptions::default())
        .await
        .unwrap();
    let m = JobManager::open(JobsConfig::default(), Some(store.clone())).await;
    (store, m)
}

/// A Tools-form nmap run (no service) lands in Services, named after the
/// job, with its command line; the same output again changes nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_finished_nmap_job_is_imported() {
    let dir = scratch("tools");
    let (store, m) = open(&dir).await;
    let mut events = m.subscribe();
    let id = m.submit(nmap_job(&fixture(SCAN1))).await.unwrap();
    let (import, done) = import_then_done(&mut events, id).await;
    assert_eq!(done.state, JobState::Done, "{done:?}");
    let ImportOutcome::Imported(r) = import.unwrap() else {
        panic!("not imported");
    };
    assert_eq!(r.file_name, format!("job #{} nmap", id.0));
    assert!(
        matches!(&done.import, Some(JobImport::Imported { name, .. }) if *name == r.file_name),
        "the final row carries it: {:?}",
        done.import
    );
    assert_eq!(r.nmap_args.as_deref(), Some(done.display_command.as_str()));
    assert_eq!((r.counts.hosts_new, r.counts.services_seen), (3, 7));
    assert_eq!(store.hosts().await.unwrap().len(), 3);
    let https = store
        .services(None)
        .await
        .unwrap()
        .into_iter()
        .find(|s| s.port == 443)
        .unwrap();
    assert_eq!(https.tunnel, Some(Tunnel::Ssl));
    // The job's own results keep the tunnel too (QA-185).
    let rec = m.record(id).await.unwrap();
    assert!(rec.parsed.iter().any(|d| matches!(
        d,
        Discovery::OpenPort { port: 443, tunnel: Some(t), .. } if t == "ssl"
    )));
    // Nothing had seen these ports before: each is new (E3).
    assert_eq!(rec.fresh.len(), rec.parsed.len());
    for (d, fresh) in rec.parsed.iter().zip(&rec.fresh) {
        let want = matches!(d, Discovery::OpenPort { .. }).then_some(true);
        assert_eq!(*fresh, want, "{d:?}");
    }
    // Same bytes: a no-op naming the first import.
    let again = m.submit(nmap_job(&fixture(SCAN1))).await.unwrap();
    let (import, _) = import_then_done(&mut events, again).await;
    assert!(matches!(import, Ok(ImportOutcome::Duplicate(ref d)) if d.id == r.id));
    assert_eq!(store.imports().await.unwrap().len(), 1);
    // L1 must-fix 1: the outcome is on the final row and kept with the
    // job, so it reads the same after a restart.
    assert!(m.shutdown(Duration::from_secs(5)).await);
    drop(m);
    drop(store);
    let (_, m) = open(&dir).await;
    let rows = m.list(10).await.unwrap();
    let first = rows.iter().find(|r| r.id == id).unwrap();
    assert_eq!(
        first.import,
        Some(JobImport::Imported {
            import_id: r.id.0,
            name: format!("job #{} nmap", id.0),
            hosts_new: 3,
            hosts_up: 3,
            services_seen: 7,
            skipped: 0,
        })
    );
    let second = rows.iter().find(|r| r.id == again).unwrap();
    assert_eq!(
        second.import,
        Some(JobImport::Duplicate {
            import_id: r.id.0,
            name: format!("job #{} nmap", id.0),
        })
    );
    assert!(m.shutdown(Duration::from_secs(5)).await);
    let _ = std::fs::remove_dir_all(dir);
}

/// A service-linked NSE action merges its scripts into the service and
/// keeps `ssl`; output that is not a scan says why it was not imported.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nse_jobs_merge_into_the_service_and_bad_output_explains() {
    let dir = scratch("nse");
    let (store, m) = open(&dir).await;
    store
        .import_file(fixture(SCAN1))
        .await
        .map(|o| assert!(matches!(o, ImportOutcome::Imported(_))))
        .unwrap();
    let svc = store
        .services(None)
        .await
        .unwrap()
        .into_iter()
        .find(|s| s.port == 443)
        .unwrap();
    let nse = dir.join("nse.xml");
    std::fs::write(
        &nse,
        r#"<nmaprun args="nmap --script ssl-cert" start="1893456000"><host><status state="up"/><address addr="192.0.2.10"/><ports><port protocol="tcp" portid="443"><state state="open"/><service name="https" method="table" conf="3"/><script id="ssl-cert" output="Subject: CN=www.example"/></port></ports></host></nmaprun>"#,
    )
    .unwrap();
    let mut events = m.subscribe();
    let mut req = nmap_job(&nse);
    req.meta.service_id = Some(svc.id);
    req.meta.host_id = Some(svc.host_id);
    let id = m.submit(req).await.unwrap();
    let (import, _) = import_then_done(&mut events, id).await;
    assert!(
        matches!(import, Ok(ImportOutcome::Imported(_))),
        "{import:?}"
    );
    // The first import had this port already.
    let rec = m.record(id).await.unwrap();
    let port = rec
        .parsed
        .iter()
        .position(|d| matches!(d, Discovery::OpenPort { port: 443, .. }))
        .unwrap();
    assert_eq!(rec.fresh.get(port), Some(&Some(false)));
    let after = store
        .services(Some(svc.host_id))
        .await
        .unwrap()
        .into_iter()
        .find(|s| s.id == svc.id)
        .unwrap();
    assert_eq!(after.tunnel, Some(Tunnel::Ssl));
    assert_eq!(after.name.as_deref(), Some("http"));
    assert_eq!(after.product.as_deref(), Some("nginx"));
    assert!(after.scripts.iter().any(|s| s.id == "ssl-cert"));

    // nmap that printed its normal output instead of XML.
    let normal = dir.join("normal.txt");
    std::fs::write(
        &normal,
        "Starting Nmap 7.94\nNmap scan report for 192.0.2.10\nHost is up.\n",
    )
    .unwrap();
    let id = m.submit(nmap_job(&normal)).await.unwrap();
    let (import, _) = import_then_done(&mut events, id).await;
    let e = import.unwrap_err();
    assert!(e.starts_with("this is nmap's normal output"), "{e}");
    let row = m
        .list(10)
        .await
        .unwrap()
        .into_iter()
        .find(|r| r.id == id)
        .unwrap();
    assert!(
        matches!(&row.import, Some(JobImport::Refused { reason }) if reason == &e),
        "{:?}",
        row.import
    );
    assert!(m.shutdown(Duration::from_secs(5)).await);
    let _ = std::fs::remove_dir_all(dir);
}

/// QA (L1): an NSE job with credentials in `--script-args` (`smbpass=`,
/// which no generic secret word matches) never stores them: not in the
/// import record, the job row or the stored XML (whose own `args` echoes
/// the command line).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn script_arg_credentials_never_reach_the_import() {
    const SECRET: &str = "Hunter2Zq";
    let dir = scratch("secret");
    let (store, m) = open(&dir).await;
    let mut events = m.subscribe();
    let xml = dir.join("out.xml");
    std::fs::write(
        &xml,
        format!(
            r#"<?xml version="1.0"?><nmaprun args="nmap --script smb-enum-shares --script-args smbuser=admin,smbpass={SECRET} 192.0.2.10" start="100"><host><status state="up"/><address addr="192.0.2.10"/><ports><port protocol="tcp" portid="445"><state state="open"/><service name="microsoft-ds" method="probed"/></port></ports></host></nmaprun>"#
        ),
    )
    .unwrap();
    let mut req = nmap_job(&xml);
    req.spec = CommandSpec::new("sh")
        .arg("-c")
        .arg("cat \"$0\"")
        .arg(xml.to_str().unwrap())
        .arg("--script-args")
        .arg(format!("smbuser=admin,smbpass={SECRET}"));
    let id = m.submit(req).await.unwrap();
    let (import, done) = import_then_done(&mut events, id).await;
    assert_eq!(done.state, JobState::Done, "{done:?}");
    assert!(
        !done.display_command.contains(SECRET),
        "{}",
        done.display_command
    );
    let ImportOutcome::Imported(r) = import.unwrap() else {
        panic!("not imported");
    };
    let args = r.nmap_args.unwrap_or_default();
    assert!(!args.contains(SECRET), "{args}");
    assert!(args.contains("smbpass=«redacted»"), "{args}");
    let rec = m.record(id).await.unwrap();
    assert!(
        !String::from_utf8_lossy(&rec.output).contains(SECRET),
        "stored output keeps the secret"
    );
    for i in store.imports().await.unwrap() {
        assert!(!i.nmap_args.unwrap_or_default().contains(SECRET));
    }
    assert!(m.shutdown(Duration::from_secs(5)).await);
    let _ = std::fs::remove_dir_all(dir);
}

/// A job that is not nmap's, or nmap's that failed, imports nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_finished_nmap_jobs_import() {
    let dir = scratch("other");
    let (store, m) = open(&dir).await;
    let mut events = m.subscribe();
    let mut failed = nmap_job(&fixture(SCAN1));
    failed.spec = CommandSpec::new("sh")
        .arg("-c")
        .arg(format!("cat '{}'; exit 3", fixture(SCAN1).display()));
    let id = m.submit(failed).await.unwrap();
    let mut plain = nmap_job(&fixture(SCAN1));
    plain.meta.parser = None;
    let id2 = m.submit(plain).await.unwrap();
    for j in [id, id2] {
        loop {
            match tokio::time::timeout(LIMIT, events.recv())
                .await
                .unwrap()
                .unwrap()
            {
                JobEvent::Imported { id: x, .. } if x == j => panic!("job {j} imported"),
                JobEvent::Changed(s) if s.id == j && s.state.is_finished() => break,
                _ => {}
            }
        }
    }
    assert!(store.imports().await.unwrap().is_empty());
    assert!(m.shutdown(Duration::from_secs(5)).await);
    let _ = std::fs::remove_dir_all(dir);
}

/// QA-176: an ffuf run's dropped hits are counted under the service
/// (invalid, another host), and its URLs sort naturally.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ffuf_drops_are_counted_and_urls_sort_naturally() {
    let dir = scratch("ffuf");
    let (store, m) = open(&dir).await;
    store.import_file(fixture(SCAN1)).await.unwrap();
    let svc = store
        .services(None)
        .await
        .unwrap()
        .into_iter()
        .find(|s| s.port == 80)
        .unwrap();
    let report = dir.join("ffuf.json");
    let hit = |p: &str| format!(r#"{{"url":"http://192.0.2.10/{p}","status":200,"length":1}}"#);
    let results = [
        hit("p10"),
        hit("p2"),
        hit("p1"),
        r#"{"url":"javascript:alert(1)","status":200}"#.to_owned(),
        r#"{"url":"http://user:pw@192.0.2.10/x","status":200}"#.to_owned(),
        r#"{"url":"http://LOCALHOST/UP","status":200}"#.to_owned(),
    ]
    .join(",");
    std::fs::write(
        &report,
        format!(r#"{{"commandline":"ffuf","results":[{results}]}}"#),
    )
    .unwrap();
    let spec = CommandSpec::new("cat").arg(report.to_str().unwrap());
    let mut req = JobRequest::new(
        spec,
        JobMeta::new(
            "http.ffuf.common",
            "ffuf",
            "http://192.0.2.10/FUZZ",
            vec!["192.0.2.10".to_owned()],
            JobScope::allowed(),
        ),
    );
    req.meta.parser = Some(Arc::new(Ffuf));
    req.meta.service_id = Some(svc.id);
    req.meta.host_id = Some(svc.host_id);
    let id = m.submit(req).await.unwrap();
    let start = Instant::now();
    let done = loop {
        let rows = m.list(10).await.unwrap();
        if let Some(s) = rows
            .into_iter()
            .find(|s| s.id == id && s.state.is_finished())
        {
            break s;
        }
        assert!(start.elapsed() < LIMIT);
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert_eq!(done.state, JobState::Done);
    assert_eq!(done.results, 4, "dropped counts are not results");
    let urls: Vec<String> = store
        .discovered_urls(svc.id)
        .await
        .unwrap()
        .into_iter()
        .map(|u| u.url)
        .collect();
    assert_eq!(
        urls,
        [
            "http://192.0.2.10/p1",
            "http://192.0.2.10/p2",
            "http://192.0.2.10/p10"
        ]
    );
    let t = store.url_tally(svc.id).await.unwrap().unwrap();
    assert_eq!(t.job_id, Some(id));
    assert_eq!((t.kept, t.invalid, t.foreign, t.capped), (3, 2, 1, 0));
    assert_eq!(t.found(), 6);
    // QA-203: the job's own row says the same (its end toast counts it).
    assert_eq!(done.urls, Some(t.clone()), "live summary");
    let stored = store.job(id, 1024).await.unwrap().unwrap();
    assert_eq!(stored.summary.urls, Some(t), "stored summary");
    assert!(m.shutdown(Duration::from_secs(5)).await);
    let _ = std::fs::remove_dir_all(dir);
}

/// QA-212: a run that lists the same URL many times files it once, and the
/// kept tally matches the rows (and so the tree's `URLs · N` and the head's
/// `N of M kept`), rather than counting each duplicate as kept.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ffuf_duplicate_hits_are_counted_once() {
    let dir = scratch("ffuf-dup");
    let (store, m) = open(&dir).await;
    store.import_file(fixture(SCAN1)).await.unwrap();
    let svc = store
        .services(None)
        .await
        .unwrap()
        .into_iter()
        .find(|s| s.port == 80)
        .unwrap();
    let report = dir.join("ffuf.json");
    let hit = |p: &str| format!(r#"{{"url":"http://192.0.2.10/{p}","status":200,"length":1}}"#);
    // /dup appears four times, /uniq once, plus one invalid URL.
    let results = [
        hit("dup"),
        hit("uniq"),
        hit("dup"),
        hit("dup"),
        r#"{"url":"javascript:alert(1)","status":200}"#.to_owned(),
        hit("dup"),
    ]
    .join(",");
    std::fs::write(
        &report,
        format!(r#"{{"commandline":"ffuf","results":[{results}]}}"#),
    )
    .unwrap();
    let spec = CommandSpec::new("cat").arg(report.to_str().unwrap());
    let mut req = JobRequest::new(
        spec,
        JobMeta::new(
            "http.ffuf.common",
            "ffuf",
            "http://192.0.2.10/FUZZ",
            vec!["192.0.2.10".to_owned()],
            JobScope::allowed(),
        ),
    );
    req.meta.parser = Some(Arc::new(Ffuf));
    req.meta.service_id = Some(svc.id);
    req.meta.host_id = Some(svc.host_id);
    let id = m.submit(req).await.unwrap();
    let start = Instant::now();
    let done = loop {
        let rows = m.list(10).await.unwrap();
        if let Some(s) = rows
            .into_iter()
            .find(|s| s.id == id && s.state.is_finished())
        {
            break s;
        }
        assert!(start.elapsed() < LIMIT);
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert_eq!(done.state, JobState::Done);
    let rows = store.discovered_urls(svc.id).await.unwrap().len();
    assert_eq!(rows, 2, "two distinct URLs, duplicates merged");
    let t = store.url_tally(svc.id).await.unwrap().unwrap();
    // kept matches the rows, not the five successful upserts.
    assert_eq!((t.kept, t.invalid, t.foreign, t.capped), (2, 1, 0, 0));
    assert_eq!(done.urls.as_ref().map(|u| u.kept), Some(2), "live summary");
    assert!(m.shutdown(Duration::from_secs(5)).await);
    let _ = std::fs::remove_dir_all(dir);
}
