//! Playtest F4: a finished job's results go into the Map wherever the job
//! was started (the Jobs form included), each record keeps its job, and
//! filing a job again duplicates nothing.
//!
//! Safety: the "tools" are `cat` and `sh -c printf` printing fixtures; no
//! real ffuf, subfinder or sslscan is ever started and nothing touches the
//! network.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)] // test code: failures should be loud

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use hexe_core::assets::{AssetOptions, AssetStore, HostnameSource, Service};
use hexe_core::jobs::{
    JobId, JobImport, JobManager, JobMeta, JobRequest, JobScope, JobState, JobSummary, JobsConfig,
    MapEntry, MapFiled,
};
use hexe_core::tools::{CommandSpec, Ffuf, Sslscan, Subfinder, Tool};

const LIMIT: Duration = Duration::from_secs(30);
const SCAN1: &str = "tests/fixtures/assets/scan1.xml";
const SUBFINDER: &str = "tests/fixtures/tools/subfinder.jsonl";

fn fixture(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(rel)
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "hexe-f4-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A store with scan1 imported (192.0.2.10 `www.example`: 22, 80, 443)
/// and a jobs manager on it.
async fn open(dir: &Path) -> (AssetStore, JobManager) {
    let store = AssetStore::open(dir.join("assets.sqlite"), AssetOptions::default())
        .await
        .unwrap();
    store.import_file(fixture(SCAN1)).await.unwrap();
    let m = JobManager::open(JobsConfig::default(), Some(store.clone())).await;
    (store, m)
}

/// A Jobs-form job (no host or service linked): `file` printed by `cat`,
/// read by `tool`'s parser, aimed at `hosts`.
fn form_job(tool: Arc<dyn Tool>, file: &Path, target: &str, hosts: &[&str]) -> JobRequest {
    let spec = CommandSpec::new("cat").arg(file.to_str().unwrap());
    let mut req = JobRequest::new(
        spec,
        JobMeta::new(
            tool.id(),
            tool.id(),
            target,
            hosts.iter().map(|h| (*h).to_owned()).collect(),
            JobScope::allowed(),
        ),
    );
    req.meta.parser = Some(tool);
    req
}

/// Runs `req` to its end (the final row, import included).
async fn run(m: &JobManager, req: JobRequest) -> JobSummary {
    let id = m.submit(req).await.unwrap();
    let start = Instant::now();
    loop {
        let rows = m.list(20).await.unwrap();
        if let Some(s) = rows
            .into_iter()
            .find(|s| s.id == id && s.state.is_finished())
        {
            return s;
        }
        assert!(start.elapsed() < LIMIT, "job {id:?} did not finish");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn filed(s: &JobSummary) -> &MapFiled {
    match &s.import {
        Some(JobImport::Filed(f)) => f,
        other => panic!("not filed: {other:?}"),
    }
}

async fn service(store: &AssetStore, host: &str, port: u16) -> Service {
    let hosts = store.hosts().await.unwrap();
    let h = hosts
        .iter()
        .find(|h| {
            h.addresses.iter().any(|a| a.to_string() == host)
                || h.hostnames.iter().any(|n| n.name == host)
        })
        .unwrap_or_else(|| panic!("no host {host}"));
    store
        .services(Some(h.id))
        .await
        .unwrap()
        .into_iter()
        .find(|s| s.port == port)
        .unwrap_or_else(|| panic!("no service {host}:{port}"))
}

/// Jobs-form ffuf: the run's own target origin becomes a host and a
/// service, a hit on a known service goes under it, another origin is
/// named and kept in the job only; every URL keeps the job; again is a
/// no-op.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_jobs_form_ffuf_run_files_its_urls_by_origin() {
    let dir = scratch("ffuf");
    let (store, m) = open(&dir).await;
    let report = dir.join("ffuf.json");
    std::fs::write(
        &report,
        r#"{"commandline":"ffuf -u https://app.example/FUZZ","results":[
            {"url":"https://app.example/admin","status":301,"length":169,"redirectlocation":"https://app.example/admin/"},
            {"url":"https://app.example/robots.txt","status":200,"length":42},
            {"url":"https://app.example/robots.txt","status":200,"length":42},
            {"url":"http://WWW.Example/server-status","status":403},
            {"url":"http://evil.example/x","status":200},
            {"url":"not a url","status":200}
        ]}"#,
    )
    .unwrap();
    let done = run(
        &m,
        form_job(
            Arc::new(Ffuf),
            &report,
            "https://app.example/FUZZ",
            &["app.example"],
        ),
    )
    .await;
    assert_eq!(done.state, JobState::Done, "{done:?}");
    let f = filed(&done).clone();
    assert_eq!(
        (f.urls, f.services, f.services_new, f.hosts_new),
        (3, 2, 1, 1),
        "{f:?}"
    );
    assert!(f.skipped >= 1, "{f:?}");
    assert!(
        f.skipped_origins
            .iter()
            .any(|o| o.origin == "evil.example:80" && o.urls == 1),
        "{f:?}"
    );
    assert_eq!(
        f.entry,
        Some(MapEntry {
            host: "app.example".to_owned(),
            port: Some(443)
        })
    );
    // The new service is the job's, marked so; its URLs carry the job.
    let app = service(&store, "app.example", 443).await;
    assert_eq!(app.source.as_deref(), Some("ffuf job"));
    let urls = store.discovered_urls(app.id).await.unwrap();
    assert_eq!(urls.len(), 2);
    assert!(urls.iter().all(|u| u.job_id == Some(done.id)));
    let www = service(&store, "192.0.2.10", 80).await;
    let urls = store.discovered_urls(www.id).await.unwrap();
    assert_eq!(urls.len(), 1);
    assert_eq!(urls[0].job_id, Some(done.id));
    // The cards can name the job.
    assert_eq!(
        store.jobs_on_service(app.id, 10).await.unwrap(),
        vec![done.id]
    );
    assert_eq!(
        store.jobs_on_service(www.id, 10).await.unwrap(),
        vec![done.id]
    );
    let hosts_before = store.hosts().await.unwrap().len();
    // Filed again: the same rows, nothing new.
    let again = m.file_in_map(done.id).await.unwrap().unwrap();
    assert_eq!((again.urls, again.services_new, again.hosts_new), (3, 0, 0));
    assert_eq!(store.hosts().await.unwrap().len(), hosts_before);
    assert_eq!(store.discovered_urls(app.id).await.unwrap().len(), 2);
    // Kept with the job across a restart.
    assert!(m.shutdown(Duration::from_secs(5)).await);
    drop(m);
    let m = JobManager::open(JobsConfig::default(), Some(store.clone())).await;
    let row = m
        .list(20)
        .await
        .unwrap()
        .into_iter()
        .find(|r| r.id == done.id)
        .unwrap();
    assert!(matches!(row.import, Some(JobImport::Filed(ref g)) if g.urls == 3));
}

/// subfinder: each valid name at or under the domain it was run on
/// becomes a host (source `job`, linked to the job); a name outside it is
/// named and kept in the job only; again is a no-op.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn subfinder_names_become_hosts() {
    let dir = scratch("subfinder");
    let (store, m) = open(&dir).await;
    let out = dir.join("subfinder.jsonl");
    let mut text = std::fs::read_to_string(fixture(SUBFINDER)).unwrap();
    text.push_str("{\"host\":\"evil.test\",\"input\":\"example.com\"}\n");
    text.push_str("{\"host\":\"-oX bad\",\"input\":\"example.com\"}\n");
    std::fs::write(&out, text).unwrap();
    let before = store.hosts().await.unwrap().len();
    let done = run(
        &m,
        form_job(Arc::new(Subfinder), &out, "example.com", &["example.com"]),
    )
    .await;
    let f = filed(&done).clone();
    // www, api, mail and vpn (the fixture's broken lines are the parser's).
    assert_eq!((f.names, f.hosts_new), (4, 4), "{f:?}");
    assert_eq!(f.skipped, 2, "{f:?}");
    assert_eq!(f.skipped_origins.len(), 1, "only a valid name is named");
    assert_eq!(f.skipped_origins[0].origin, "evil.test");
    assert_eq!(f.entry.as_ref().unwrap().port, None);
    let hosts = store.hosts().await.unwrap();
    assert_eq!(hosts.len(), before + 4);
    let api = hosts
        .iter()
        .find(|h| h.hostnames.iter().any(|n| n.name == "api.example.com"))
        .unwrap();
    assert!(api
        .hostnames
        .iter()
        .all(|n| n.validated && n.source == HostnameSource::Job));
    assert!(api.last_import.is_none(), "never scanned");
    assert_eq!(store.jobs_on_host(api.id, 10).await.unwrap(), vec![done.id]);
    assert!(!hosts
        .iter()
        .any(|h| h.hostnames.iter().any(|n| n.name.contains("evil"))));
    // Again: found, not added.
    let again = m.file_in_map(done.id).await.unwrap().unwrap();
    assert_eq!((again.names, again.hosts_new), (4, 0));
    assert_eq!(store.hosts().await.unwrap().len(), before + 4);
}

/// Jobs-form sslscan: the result goes under the Map's service on its
/// host:port with the job; one for a host:port the Map has no service
/// for is kept in the job only; again duplicates no TLS row.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_jobs_form_sslscan_files_under_the_matching_service() {
    let dir = scratch("sslscan");
    let (store, m) = open(&dir).await;
    let xml = |host: &str, port: u16| {
        format!(
            r#"<ssltest host="{host}" sniname="{host}" port="{port}"><protocol type="tls" version="1.0" enabled="1"/><cipher status="accepted" sslversion="TLSv1.0" bits="112" cipher="DES-CBC3-SHA" strength="medium"/></ssltest>"#
        )
    };
    let out = dir.join("sslscan.xml");
    std::fs::write(
        &out,
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><document title="SSLScan Results" version="2.0.0-fake">{}{}</document>"#,
            xml("192.0.2.10", 443),
            xml("198.51.100.9", 8443)
        ),
    )
    .unwrap();
    let done = run(
        &m,
        form_job(Arc::new(Sslscan), &out, "192.0.2.10:443", &["192.0.2.10"]),
    )
    .await;
    let f = filed(&done).clone();
    assert_eq!((f.tls, f.services, f.skipped), (1, 1, 1), "{f:?}");
    assert_eq!(f.skipped_origins[0].origin, "198.51.100.9:8443");
    assert_eq!(
        f.entry,
        Some(MapEntry {
            host: "192.0.2.10".to_owned(),
            port: Some(443)
        })
    );
    let https = service(&store, "192.0.2.10", 443).await;
    let tls = store.tls_results(https.id).await.unwrap();
    assert_eq!(tls.len(), 1);
    assert_eq!(tls[0].job_id, done.id);
    m.file_in_map(done.id).await.unwrap().unwrap();
    assert_eq!(store.tls_results(https.id).await.unwrap().len(), 1);
}

/// What is not filed: an nmap job (its XML is a scan import of its own),
/// a job that did not end `done`, an unknown job.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_finished_non_nmap_jobs_are_filed() {
    let dir = scratch("none");
    let (store, m) = open(&dir).await;
    let nmap = form_job(
        Arc::new(hexe_core::tools::Nmap),
        &fixture(SCAN1),
        "192.0.2.10",
        &["192.0.2.10"],
    );
    let done = run(&m, nmap).await;
    assert!(!matches!(done.import, Some(JobImport::Filed(_))));
    assert_eq!(m.file_in_map(done.id).await.unwrap(), None);
    // A failing run of a URL tool.
    let spec = CommandSpec::new("sh").args(["-c", "exit 3"]);
    let mut req = JobRequest::new(
        spec,
        JobMeta::new(
            "ffuf",
            "ffuf",
            "https://app.example/FUZZ",
            vec!["app.example".to_owned()],
            JobScope::allowed(),
        ),
    );
    req.meta.parser = Some(Arc::new(Ffuf));
    let failed = run(&m, req).await;
    assert_ne!(failed.state, JobState::Done);
    assert_eq!(failed.import, None);
    assert_eq!(store.file_job_results(JobId(9999)).await.unwrap(), None);
}

/// User decision 2026-12-15: a job's results enter the Map even for hosts
/// out of scope or excluded (the Map marks them); filing never reads or
/// changes the scope. subfinder run on the in-scope `example.com` finds
/// `www` (out of scope: the include names `example.com` alone) and `api`
/// (excluded): both become hosts, and the scope is what it was.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn out_of_scope_and_excluded_results_are_filed_and_scope_is_unchanged() {
    use hexe_core::scope::{Scope, ScopeRule, ScopeStatus, SharedScope};

    let dir = scratch("scope");
    let (store, m) = open(&dir).await;
    let scope = Scope::new()
        .include(ScopeRule::host("example.com").unwrap())
        .exclude(ScopeRule::host("api.example.com").unwrap());
    let shared = SharedScope::new(scope.clone());
    m.watch_scope(Arc::new(shared.clone()));
    assert_eq!(scope.host_status("example.com"), ScopeStatus::InScope);
    assert_eq!(
        scope.host_status("www.example.com"),
        ScopeStatus::OutOfScope
    );
    assert_eq!(scope.host_status("api.example.com"), ScopeStatus::Excluded);
    let done = run(
        &m,
        form_job(
            Arc::new(Subfinder),
            &fixture(SUBFINDER),
            "example.com",
            &["example.com"],
        ),
    )
    .await;
    assert_eq!(done.state, JobState::Done, "{done:?}");
    let f = filed(&done).clone();
    assert_eq!(f.hosts_new, 4, "{f:?}");
    let hosts = store.hosts().await.unwrap();
    for name in ["www.example.com", "api.example.com"] {
        assert!(
            hosts
                .iter()
                .any(|h| h.hostnames.iter().any(|n| n.name == name)),
            "{name} filed"
        );
    }
    assert_eq!(*shared.get(), scope, "filing never changes the scope");
}
