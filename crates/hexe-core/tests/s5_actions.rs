//! HTTP(S) actions (S5) end to end: registry action → job → parsed
//! results filed under the service → a reloaded project, and the ffuf hit
//! replay through hexe's own client.
//!
//! Safety: the "tools" are fake `/bin/sh` scripts in a `bin/` directory
//! built from scratch for each test, found through a PATH that holds only
//! that directory (checked with `command -v` before anything runs). No
//! real ffuf, sslscan or nmap is ever looked up or started, and nothing
//! connects anywhere but 127.0.0.1 (the documentation addresses in the
//! scan are never contacted: the fake tools only print).
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)] // test code: failures should be loud

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

static NO_PROBLEMS: BTreeMap<String, &str> = BTreeMap::new();

use hexe_core::actions::replay::CancellationToken;
use hexe_core::actions::{
    plan_replay, replay, ActionRegistry, Approval, Availability, PrepareEnv, ReplayOptions,
    TrustedActions,
};
use hexe_core::assets::{
    AssetOptions, AssetStore, DiscoveredUrl, Host, ImportOutcome, Service, ServiceId,
    TlsFindingTarget, TlsIssueKind,
};
use hexe_core::history::{HistoryStore, StoreOptions, ToolSource};
use hexe_core::jobs::{JobId, JobManager, JobState, JobsConfig};
use hexe_core::net::{Client, ClientConfig};
use hexe_core::tools::{AlwaysAllow, Decision, TargetPolicy};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const LIMIT: Duration = Duration::from_secs(30);

const SCAN: &str = include_str!("fixtures/assets/scan1.xml");

const FAKE_FFUF: &str = r#"#!/bin/sh
# Fake ffuf (S5 tests): writes a JSON report to -o, prints one line.
out=""
url=""
while [ $# -gt 0 ]; do
  case "$1" in
    -o) out="$2"; shift 2 ;;
    -u) url="$2"; shift 2 ;;
    *) shift ;;
  esac
done
base="${url%FUZZ}"
echo "fake ffuf: $url"
printf '{"commandline":"fake","results":[{"url":"%sadmin","status":301,"length":169,"words":5,"lines":8,"content-type":"text/html","redirectlocation":"%sadmin/","input":{"FUZZ":"admin"}},{"url":"%srobots.txt","status":200,"length":42},{"url":"http://evil.example/x","status":200},{"url":"%sa b","status":200}]}' "$base" "$base" "$base" "$base" > "$out"
"#;

const FAKE_SSLSCAN: &str = r#"#!/bin/sh
# Fake sslscan (S5 tests): prints a banner and an XML report for the
# last argument (host:port).
for a; do t="$a"; done
host="${t%:*}"
port="${t##*:}"
printf 'Version: fake\n<?xml version="1.0" encoding="UTF-8"?>\n<document title="SSLScan Results" version="2.0.0-fake"><ssltest host="%s" sniname="%s" port="%s"><protocol type="tls" version="1.0" enabled="1"/><protocol type="tls" version="1.2" enabled="1"/><cipher status="accepted" sslversion="TLSv1.0" bits="112" cipher="DES-CBC3-SHA" strength="medium"/><certificates><certificate type="short"><signature-algorithm>sha256WithRSAEncryption</signature-algorithm><pk error="false" type="RSA" bits="1024"/><subject><![CDATA[www.example]]></subject><self-signed>true</self-signed><expired>false</expired></certificate></certificates></ssltest></document>\n' "$host" "$host" "$port"
"#;

/// A fresh directory under the build's temp dir.
fn scratch(name: &str) -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "hexe-s5-{name}-{}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Writes an executable script through a `/bin/sh` child, so this process
/// never holds a write descriptor to a file it later runs (no ETXTBSY).
fn install(bin: &Path, name: &str, script: &str) -> PathBuf {
    let path = bin.join(name);
    let mut child = Command::new("/bin/sh")
        .arg("-c")
        .arg("cat > \"$1\" && chmod 755 \"$1\"")
        .arg("sh")
        .arg(&path)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(script.as_bytes())
        .unwrap();
    assert!(child.wait().unwrap().success());
    path
}

/// `command -v name` with PATH = `bin` only: the fake, never a real tool.
fn resolve(bin: &Path, name: &str) -> PathBuf {
    let out = Command::new("/bin/sh")
        .arg("-c")
        .arg(format!("command -v {name}"))
        .env_clear()
        .env("PATH", bin)
        .output()
        .unwrap();
    let found = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
    assert_eq!(found, bin.join(name), "{name} must resolve to the fake");
    found
}

struct Fixture {
    dir: PathBuf,
    store: AssetStore,
    host: Host,
    services: Vec<Service>,
    tools: BTreeMap<String, Availability>,
    wordlists: BTreeMap<String, PathBuf>,
}

async fn fixture(name: &str) -> Fixture {
    let dir = scratch(name);
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    install(&bin, "ffuf", FAKE_FFUF);
    install(&bin, "sslscan", FAKE_SSLSCAN);
    let mut tools = BTreeMap::new();
    for t in ["ffuf", "sslscan"] {
        tools.insert(
            t.to_owned(),
            Availability::Present {
                path: resolve(&bin, t),
                version: Some("fake".to_owned()),
            },
        );
    }
    let words = dir.join("words.txt");
    std::fs::write(&words, "admin\nrobots.txt\n").unwrap();
    let mut wordlists = BTreeMap::new();
    wordlists.insert("common".to_owned(), words);
    let store = AssetStore::open(dir.join("assets.sqlite"), AssetOptions::default())
        .await
        .unwrap();
    let out = store
        .import_bytes("scan1.xml", SCAN.as_bytes().to_vec())
        .await
        .unwrap();
    assert!(matches!(out, ImportOutcome::Imported(_)));
    let host = store
        .hosts()
        .await
        .unwrap()
        .into_iter()
        .find(|h| h.addresses.first().map(ToString::to_string).as_deref() == Some("192.0.2.10"))
        .unwrap();
    let services = store.services(Some(host.id)).await.unwrap();
    Fixture {
        dir,
        store,
        host,
        services,
        tools,
        wordlists,
    }
}

impl Fixture {
    fn service(&self, port: u16) -> &Service {
        self.services.iter().find(|s| s.port == port).unwrap()
    }

    /// Prepares, approves and runs action `id` on `port`; the job id.
    async fn run(&self, jobs: &JobManager, id: &str, port: u16) -> JobId {
        let reg = ActionRegistry::builtin().unwrap();
        let trusted = TrustedActions::new();
        let env = PrepareEnv {
            session: None,
            policy: &AlwaysAllow,
            tools: &self.tools,
            wordlists: &self.wordlists,
            wordlist_problems: &NO_PROBLEMS,
            trusted: &trusted,
            creds: hexe_core::actions::CredEnv::NONE,
        };
        let prepared = reg
            .prepare(id, &self.host, self.service(port), &env)
            .unwrap();
        let approved = prepared
            .approve(Approval {
                command_confirmed: true,
                scope_override: None,
            })
            .unwrap();
        let job = jobs.submit(approved.job_request()).await.unwrap();
        let start = Instant::now();
        loop {
            let rows = jobs.list(100).await.unwrap();
            if let Some(s) = rows.iter().find(|s| s.id == job) {
                if s.state.is_finished() {
                    assert_eq!(s.state, JobState::Done, "{s:?}");
                    return job;
                }
            }
            assert!(start.elapsed() < LIMIT, "job did not finish");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ffuf_hits_are_filed_under_the_service_and_survive_a_reload() {
    let fx = fixture("ffuf").await;
    let jobs = JobManager::open(JobsConfig::default(), Some(fx.store.clone())).await;
    let http = fx.service(80).id;
    let job = fx.run(&jobs, "http.ffuf.common", 80).await;

    let rec = jobs.record(job).await.unwrap();
    // The exact command and the raw output are in the JobRecord.
    assert!(
        rec.summary
            .display_command
            .contains("-u http://www.example/FUZZ -w"),
        "{}",
        rec.summary.display_command
    );
    assert!(rec.summary.display_command.contains("bin/ffuf"));
    let raw = String::from_utf8_lossy(&rec.output).into_owned();
    assert!(raw.contains("evil.example"), "raw output is kept: {raw}");

    let urls = fx.store.discovered_urls(http).await.unwrap();
    let shown: Vec<&str> = urls.iter().map(|u| u.url.as_str()).collect();
    // The other host and the URL with a space never make it in.
    assert_eq!(
        shown,
        ["http://www.example/admin", "http://www.example/robots.txt"]
    );
    assert_eq!(urls[0].status, Some(301));
    assert_eq!(
        urls[0].redirect.as_deref(),
        Some("http://www.example/admin/")
    );
    assert_eq!(urls[0].job_id, Some(job));
    // Nothing under the other services.
    assert!(fx
        .store
        .discovered_urls(fx.service(443).id)
        .await
        .unwrap()
        .is_empty());

    // Run again: upserted, not duplicated.
    fx.run(&jobs, "http.ffuf.common", 80).await;
    assert_eq!(fx.store.discovered_urls(http).await.unwrap().len(), 2);

    // A project reload reads them back.
    drop(jobs);
    drop(fx.store);
    let again = AssetStore::open(fx.dir.join("assets.sqlite"), AssetOptions::default())
        .await
        .unwrap();
    let urls = again.discovered_urls(http).await.unwrap();
    assert_eq!(urls.len(), 2);
    let job_row = again.job(job, 1 << 20).await.unwrap().unwrap();
    assert!(job_row.summary.display_command.contains("bin/ffuf"));
    assert!(String::from_utf8_lossy(&job_row.output).contains("robots.txt"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sslscan_results_are_parsed_assessed_and_filed() {
    let fx = fixture("sslscan").await;
    let jobs = JobManager::open(JobsConfig::default(), Some(fx.store.clone())).await;
    let tls = fx.service(443).clone();
    let job = fx.run(&jobs, "tls.sslscan", 443).await;
    let rec = jobs.record(job).await.unwrap();
    assert!(rec.summary.display_command.contains("--xml=-"));
    assert!(rec.summary.display_command.contains("www.example:443"));

    let results = fx.store.tls_results(tls.id).await.unwrap();
    assert_eq!(results.len(), 1);
    let r = &results[0];
    assert_eq!(r.job_id, job);
    assert_eq!(r.result.host, "www.example");
    assert_eq!(r.result.port, Some(443));
    assert_eq!(r.result.enabled_protocols(), ["TLSv1.0", "TLSv1.2"]);
    let kinds: Vec<_> = r.result.issues.iter().map(|i| i.kind).collect();
    for k in [
        TlsIssueKind::LegacyProtocol,
        TlsIssueKind::WeakCipher,
        TlsIssueKind::WeakKey,
        TlsIssueKind::SelfSigned,
    ] {
        assert!(kinds.contains(&k), "{k:?} in {kinds:?}");
    }
    let draft = r
        .finding_draft(
            &TlsFindingTarget {
                host: "192.0.2.10".into(),
                port: 443,
                service: Some("ssl/http".into()),
            },
            "tester",
        )
        .unwrap();
    assert!(draft
        .references
        .contains(&hexe_core::findings::Reference::Cwe(326)));
    assert!(draft
        .references
        .contains(&hexe_core::findings::Reference::Cwe(327)));
    assert!(draft.clone().normalise().is_ok());

    drop(jobs);
    drop(fx.store);
    let again = AssetStore::open(fx.dir.join("assets.sqlite"), AssetOptions::default())
        .await
        .unwrap();
    assert_eq!(again.tls_results(tls.id).await.unwrap(), results);
}

/// Answers every connection with a tiny 200 and counts requests.
async fn server() -> (u16, Arc<AtomicUsize>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let hits = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&hits);
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            let counter = Arc::clone(&counter);
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let mut got = Vec::new();
                while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                    match sock.read(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => got.extend_from_slice(&buf[..n]),
                    }
                }
                counter.fetch_add(1, Ordering::SeqCst);
                let _ = sock
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    )
                    .await;
            });
        }
    });
    (port, hits)
}

#[derive(Debug)]
struct LoopbackOnly;
impl TargetPolicy for LoopbackOnly {
    fn check(&self, host: &str) -> Decision {
        if host == "127.0.0.1" {
            Decision::Allowed
        } else {
            Decision::NeedsConfirmation
        }
    }
}

fn hit(url: String) -> DiscoveredUrl {
    DiscoveredUrl {
        described: Vec::new(),
        import_id: None,
        id: 0,
        service_id: ServiceId(1),
        url,
        status: Some(200),
        length: None,
        words: None,
        lines: None,
        content_type: None,
        redirect: None,
        job_id: None,
        first_seen: SystemTime::UNIX_EPOCH,
        last_seen: SystemTime::UNIX_EPOCH,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn replay_sends_in_scope_hits_paced_into_history() {
    let (port, hits) = server().await;
    let urls = vec![
        hit(format!("http://127.0.0.1:{port}/admin")),
        hit(format!("http://127.0.0.1:{port}/robots.txt?x=1")),
        // Out of scope: never connected to (a documentation address).
        hit("http://192.0.2.1/".to_owned()),
    ];
    let plan = plan_replay(&urls, &LoopbackOnly);
    assert_eq!(plan.items.len(), 2);
    assert_eq!(plan.skipped.len(), 1);
    let history = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap();
    let client = Client::new(ClientConfig::default()).unwrap();
    let options = ReplayOptions {
        interval: Duration::from_millis(150),
        timeout: Duration::from_secs(5),
    };
    let started = Instant::now();
    let report = replay(
        &client,
        Some(&history),
        plan,
        &LoopbackOnly,
        options,
        &CancellationToken::new(),
    )
    .await;
    assert_eq!((report.sent, report.failed), (2, 0), "{report:?}");
    assert!(started.elapsed() >= Duration::from_millis(150), "paced");
    assert_eq!(hits.load(Ordering::SeqCst), 2);
    assert_eq!(report.history_ids.len(), 2);
    for id in &report.history_ids {
        let rec = history.get(*id).await.unwrap().unwrap();
        assert_eq!(rec.summary.source, ToolSource::Tool("ffuf".into()));
        assert_eq!(rec.summary.status, Some(200));
    }

    // The scope is asked again before each request: a policy that has
    // since dropped the host sends nothing.
    let plan = plan_replay(&urls, &AlwaysAllow);
    #[derive(Debug)]
    struct Nothing;
    impl TargetPolicy for Nothing {
        fn check(&self, _: &str) -> Decision {
            Decision::NeedsConfirmation
        }
    }
    let report = replay(
        &client,
        None,
        plan,
        &Nothing,
        options,
        &CancellationToken::new(),
    )
    .await;
    assert_eq!(report.sent, 0);
    assert_eq!(report.out_of_scope, 3);
    assert_eq!(hits.load(Ordering::SeqCst), 2);

    // Cancelled before it starts: nothing goes out.
    let cancel = CancellationToken::new();
    cancel.cancel();
    let report = replay(
        &client,
        None,
        plan_replay(&urls, &LoopbackOnly),
        &LoopbackOnly,
        options,
        &cancel,
    )
    .await;
    assert!(report.cancelled);
    assert_eq!(hits.load(Ordering::SeqCst), 2);
}

/// Regression (L6 QA): the check right before each request applies path
/// rules too: a path excluded after the plan was made is never requested.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn replay_rechecks_path_rules_before_each_request() {
    use hexe_core::scope::{Scope, ScopeRule};
    let (port, hits) = server().await;
    let urls = vec![
        hit(format!("http://127.0.0.1:{port}/admin")),
        hit(format!("http://127.0.0.1:{port}/logout?all=1")),
    ];
    let open = Scope::new().include(ScopeRule::host("127.0.0.1").unwrap());
    let plan = plan_replay(&urls, &open);
    assert_eq!(plan.items.len(), 2);
    let now = open.exclude(
        ScopeRule::host("127.0.0.1")
            .unwrap()
            .with_path("/logout")
            .unwrap(),
    );
    let client = Client::new(ClientConfig::default()).unwrap();
    let options = ReplayOptions {
        interval: Duration::from_millis(10),
        timeout: Duration::from_secs(5),
    };
    let report = replay(
        &client,
        None,
        plan,
        &now,
        options,
        &CancellationToken::new(),
    )
    .await;
    assert_eq!((report.sent, report.out_of_scope), (1, 1), "{report:?}");
    assert_eq!(hits.load(Ordering::SeqCst), 1);
}

/// Regression (L6 review, QA-211 with L7): "Replay with session" is
/// checked by the whole URL too. A path-excluded URL is never planned,
/// one excluded after the plan is never sent, and the requests that go
/// keep the session's headers.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn replay_with_session_never_sends_a_path_excluded_url() {
    use hexe_core::scope::{Scope, ScopeRule};
    let (port, heads) =
        recording_server(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            .await;
    let urls = vec![
        hit(format!("http://127.0.0.1:{port}/admin")),
        hit(format!("http://127.0.0.1:{port}/logout?all=1")),
        hit(format!("http://127.0.0.1:{port}/delete/me")),
    ];
    let scope = Scope::new()
        .include(ScopeRule::host("127.0.0.1").unwrap())
        .exclude(
            ScopeRule::host("127.0.0.1")
                .unwrap()
                .with_path("/delete")
                .unwrap(),
        );
    let mut plan = plan_replay(&urls, &scope);
    assert_eq!(plan.items.len(), 2, "{:?}", plan.skipped);
    let origin = plan.origins()[0].clone();
    let raw = format!("GET /home HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nCookie: sid=s3\r\n\r\n");
    assert_eq!(plan.apply_template(&origin, raw.as_bytes()), 2);
    // /logout is excluded after the plan: the re-check stops it.
    let now = scope.exclude(
        ScopeRule::host("127.0.0.1")
            .unwrap()
            .with_path("/logout")
            .unwrap(),
    );
    let client = Client::new(ClientConfig::default()).unwrap();
    let report = replay(&client, None, plan, &now, fast(), &CancellationToken::new()).await;
    assert_eq!((report.sent, report.out_of_scope), (1, 1), "{report:?}");
    let heads = heads.lock().unwrap().clone();
    assert_eq!(heads.len(), 1, "{heads:?}");
    assert!(
        heads[0].starts_with("GET /admin HTTP/1.1\r\n"),
        "{}",
        heads[0]
    );
    assert!(heads[0].contains("\r\nCookie: sid=s3\r\n"), "{}", heads[0]);
}

/// Answers every request with `response` and keeps each request head.
async fn recording_server(response: &'static [u8]) -> (u16, Arc<std::sync::Mutex<Vec<String>>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let heads = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = Arc::clone(&heads);
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            let seen = Arc::clone(&seen);
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let mut got = Vec::new();
                while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                    match sock.read(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => got.extend_from_slice(&buf[..n]),
                    }
                }
                seen.lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&got).into_owned());
                let _ = sock.write_all(response).await;
            });
        }
    });
    (port, heads)
}

fn fast() -> ReplayOptions {
    ReplayOptions {
        interval: Duration::from_millis(10),
        timeout: Duration::from_secs(5),
    }
}

/// Regression (S5 QA): a redirect off scope is recorded, never followed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn replay_never_follows_redirects() {
    let (port, heads) = recording_server(
        b"HTTP/1.1 302 Found\r\nLocation: http://192.0.2.1/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
    )
    .await;
    let history = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap();
    let client = Client::new(ClientConfig::default()).unwrap();
    let urls = [hit(format!("http://127.0.0.1:{port}/go"))];
    let report = replay(
        &client,
        Some(&history),
        plan_replay(&urls, &LoopbackOnly),
        &LoopbackOnly,
        fast(),
        &CancellationToken::new(),
    )
    .await;
    assert_eq!((report.sent, report.failed), (1, 0), "{report:?}");
    assert_eq!(heads.lock().unwrap().len(), 1);
    let rec = history.get(report.history_ids[0]).await.unwrap().unwrap();
    assert_eq!(rec.summary.status, Some(302));
}

/// Scope by name: `localhost` in scope; its addresses excluded or not.
#[derive(Debug)]
struct NameIn {
    exclude_loopback: bool,
}
impl TargetPolicy for NameIn {
    fn check(&self, host: &str) -> Decision {
        match host {
            "localhost" => Decision::Allowed,
            "127.0.0.1" | "::1" if self.exclude_loopback => Decision::Denied,
            _ => Decision::NeedsConfirmation,
        }
    }
}

/// Regression (S5 QA): the scope check covers the address connected to
/// (DNS rebinding), a pinned name connects to the asset host's address
/// only, and `Host`/history keep the name.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn replay_checks_and_pins_the_resolved_address() {
    let (port, heads) =
        recording_server(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            .await;
    let client = Client::new(ClientConfig::default()).unwrap();
    let urls = [hit(format!("http://localhost:{port}/a"))];
    let ok = NameIn {
        exclude_loopback: false,
    };
    let excluded = NameIn {
        exclude_loopback: true,
    };
    let never = CancellationToken::new();

    // The name resolves to an excluded address: nothing is sent.
    let plan = plan_replay(&urls, &excluded);
    assert_eq!(plan.items.len(), 1, "the name itself is in scope");
    let report = replay(&client, None, plan, &excluded, fast(), &never).await;
    assert_eq!((report.sent, report.out_of_scope), (0, 1), "{report:?}");
    assert!(heads.lock().unwrap().is_empty());

    // Pinned to the asset host's address: no DNS, and an excluded pin is
    // refused just the same.
    let mut plan = plan_replay(&urls, &excluded);
    plan.pin_to(&["127.0.0.1".parse().unwrap()]);
    let report = replay(&client, None, plan, &excluded, fast(), &never).await;
    assert_eq!((report.sent, report.out_of_scope), (0, 1), "{report:?}");
    assert!(heads.lock().unwrap().is_empty());

    // The pin is where the request goes; `Host` and history keep the name.
    let history = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap();
    let mut plan = plan_replay(&urls, &ok);
    plan.pin_to(&["127.0.0.1".parse().unwrap()]);
    assert_eq!(plan.items[0].pin.len(), 1);
    let report = replay(&client, Some(&history), plan, &ok, fast(), &never).await;
    assert_eq!(report.sent, 1, "{report:?}");
    let head = heads.lock().unwrap()[0].clone();
    assert!(
        head.contains(&format!("\r\nHost: localhost:{port}\r\n")),
        "{head}"
    );
    let rec = history.get(report.history_ids[0]).await.unwrap().unwrap();
    assert_eq!(rec.summary.host, "localhost");

    // An IP literal is never re-pinned.
    let mut plan = plan_replay(&[hit(format!("http://127.0.0.1:{port}/b"))], &AlwaysAllow);
    plan.pin_to(&["192.0.2.1".parse().unwrap()]);
    assert!(plan.items[0].pin.is_empty());
}

/// Regression (S5 QA, UX fix-now 7): a host that stopped answering ends
/// the replay after five failures in a row, not after 500 timeouts.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn replay_gives_up_after_five_failures_in_a_row() {
    // A port nothing listens on, and held for the whole test: bound but not
    // listening, so connecting is refused and no other test can get it.
    let held = tokio::net::TcpSocket::new_v4().unwrap();
    held.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let port = held.local_addr().unwrap().port();
    let client = Client::new(ClientConfig::default()).unwrap();
    let urls: Vec<_> = (0..20)
        .map(|i| hit(format!("http://127.0.0.1:{port}/{i}")))
        .collect();
    let history = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap();
    let report = replay(
        &client,
        Some(&history),
        plan_replay(&urls, &LoopbackOnly),
        &LoopbackOnly,
        fast(),
        &CancellationToken::new(),
    )
    .await;
    assert!(report.gave_up, "{report:?}");
    assert_eq!(
        (report.sent, report.failed),
        (0, hexe_core::actions::replay::MAX_FAILURES_IN_A_ROW)
    );
    assert_eq!(report.history_ids.len(), 5, "failures are logged too");
}

const FAKE_SSLSCAN_TWO: &str = r#"#!/bin/sh
# Fake sslscan (S5 QA): the scanned endpoint plus two it was never asked
# about (as markup smuggled through a certificate could add).
for a; do t="$a"; done
host="${t%:*}"
port="${t##*:}"
printf '<?xml version="1.0"?>\n<document version="fake"><ssltest host="%s" port="%s"><protocol type="tls" version="1.2" enabled="1"/></ssltest><ssltest host="198.51.100.7" port="%s"><protocol type="ssl" version="3" enabled="1"/></ssltest><ssltest host="%s" port="8443"><protocol type="ssl" version="2" enabled="1"/></ssltest></document>\n' "$host" "$port" "$port" "$host"
"#;

/// Regression (S5 QA): only a TLS result for the service's own host and
/// port is filed under it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tls_results_for_other_endpoints_are_not_filed() {
    let fx = fixture("sslscan-two").await;
    let bin = fx.dir.join("bin");
    install(&bin, "sslscan", FAKE_SSLSCAN_TWO);
    resolve(&bin, "sslscan");
    let jobs = JobManager::open(JobsConfig::default(), Some(fx.store.clone())).await;
    let tls = fx.service(443).clone();
    let job = fx.run(&jobs, "tls.sslscan", 443).await;
    let rec = jobs.record(job).await.unwrap();
    assert!(String::from_utf8_lossy(&rec.output).contains("198.51.100.7"));
    let results = fx.store.tls_results(tls.id).await.unwrap();
    assert_eq!(results.len(), 1, "{results:?}");
    assert_eq!(results[0].result.host, "www.example");
    assert_eq!(results[0].result.port, Some(443));
    assert!(results[0].result.issues.is_empty());
}

/// L3/L5 review (user decision): Send example request to Recast pins the
/// connection to the scanned address; the name only goes in `Host`. The
/// name here is under `.invalid` (RFC 6761: never resolves), so a send
/// that consulted DNS for it would fail instead of reaching the server.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_example_request_is_pinned_and_never_resolves_the_name() {
    use hexe_core::assets::{HostId, Hostname, HostnameSource, Proto};
    let (port, heads) = recording_server(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n").await;
    let host = Host {
        id: HostId(1),
        addresses: vec!["127.0.0.1".parse().unwrap()],
        mac: None,
        hostnames: vec![Hostname {
            name: "pinned.invalid".into(),
            source: HostnameSource::Ptr,
            validated: true,
        }],
        os: None,
        os_accuracy: None,
        os_cpe: Vec::new(),
        state: "up".into(),
        scripts: Vec::new(),
        first_seen: SystemTime::UNIX_EPOCH,
        last_seen: SystemTime::UNIX_EPOCH,
        last_import: None,
        notes: String::new(),
    };
    let service = Service {
        source: None,
        id: ServiceId(1),
        host_id: HostId(1),
        proto: Proto::Tcp,
        port,
        state: "open".into(),
        name: Some("http".into()),
        product: None,
        version: None,
        extrainfo: None,
        ostype: None,
        tunnel: None,
        cpe: Vec::new(),
        scripts: Vec::new(),
        first_seen: SystemTime::UNIX_EPOCH,
        last_seen: SystemTime::UNIX_EPOCH,
        last_import: None,
        seen_in_last_import: true,
    };
    let e = hexe_core::actions::example_request(&host, &service).unwrap();
    assert_eq!(
        e.target.host, "127.0.0.1",
        "an IP literal: nothing to resolve"
    );
    let client = Client::new(ClientConfig::default()).unwrap();
    let ex = client
        .send(&e.target, &e.request, &Default::default())
        .await
        .expect("sent without resolving pinned.invalid");
    assert_eq!(ex.response.status_code(), Some(200));
    let seen = heads.lock().unwrap().clone();
    assert_eq!(seen.len(), 1);
    assert!(
        seen[0].contains(&format!("\r\nHost: pinned.invalid:{port}\r\n")),
        "{seen:?}"
    );
}

/// A host with `addresses` and a validated PTR name `name`, and its
/// HTTP(S) service on `port`.
fn pinned_host(addresses: &[&str], name: Option<&str>, port: u16, tls: bool) -> (Host, Service) {
    use hexe_core::assets::{HostId, Hostname, HostnameSource, Proto, Tunnel};
    let host = Host {
        id: HostId(1),
        addresses: addresses.iter().map(|a| a.parse().unwrap()).collect(),
        mac: None,
        hostnames: name
            .map(|n| Hostname {
                name: n.into(),
                source: HostnameSource::Ptr,
                validated: true,
            })
            .into_iter()
            .collect(),
        os: None,
        os_accuracy: None,
        os_cpe: Vec::new(),
        state: "up".into(),
        scripts: Vec::new(),
        first_seen: SystemTime::UNIX_EPOCH,
        last_seen: SystemTime::UNIX_EPOCH,
        last_import: None,
        notes: String::new(),
    };
    let service = Service {
        source: None,
        id: ServiceId(1),
        host_id: HostId(1),
        proto: Proto::Tcp,
        port,
        state: "open".into(),
        name: Some("http".into()),
        product: None,
        version: None,
        extrainfo: None,
        ostype: None,
        tunnel: tls.then_some(Tunnel::Ssl),
        cpe: Vec::new(),
        scripts: Vec::new(),
        first_seen: SystemTime::UNIX_EPOCH,
        last_seen: SystemTime::UNIX_EPOCH,
        last_import: None,
        seen_in_last_import: true,
    };
    (host, service)
}

/// L5 re-review: over TLS the pinned example request connects to the
/// scanned address, sends the (never resolved) name as SNI, verifies the
/// certificate against that name and carries it in `Host`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_pinned_example_request_sends_the_name_as_sni() {
    use hexe_core::cert::CertAuthority;
    use hexe_core::net::tls::{self as ntls, UpstreamTls, ALPN_HTTP11};
    let ca_dir = tempfile::tempdir().unwrap();
    let ca = CertAuthority::load_or_create(ca_dir.path()).unwrap();
    let leaf = ca.leaf_for("pinned.invalid").unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(
        ntls::server_config(&leaf, &[ALPN_HTTP11]).unwrap(),
    ));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    type Seen = Arc<std::sync::Mutex<Vec<(Option<String>, String)>>>;
    let seen: Seen = Arc::default();
    let record = Arc::clone(&seen);
    tokio::spawn(async move {
        let (sock, _) = listener.accept().await.unwrap();
        let mut tls = acceptor.accept(sock).await.unwrap();
        let sni = tls.get_ref().1.server_name().map(str::to_owned);
        let mut got = Vec::new();
        let mut buf = [0u8; 4096];
        while !got.windows(4).any(|w| w == b"\r\n\r\n") {
            match tls.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => got.extend_from_slice(&buf[..n]),
            }
        }
        record
            .lock()
            .unwrap()
            .push((sni, String::from_utf8_lossy(&got).into_owned()));
        let _ = tls
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await;
        let _ = tls.shutdown().await;
    });
    let (host, service) = pinned_host(&["127.0.0.1"], Some("pinned.invalid"), port, true);
    let e = hexe_core::actions::example_request(&host, &service).unwrap();
    assert_eq!(e.target.host, "127.0.0.1");
    assert_eq!(e.target.sni(), "pinned.invalid");
    let client = Client::new(ClientConfig {
        tls: UpstreamTls::Verify {
            extra_roots: vec![ca.cert_der().clone()],
        },
        ..ClientConfig::default()
    })
    .unwrap();
    let ex = client
        .send(&e.target, &e.request, &Default::default())
        .await
        .expect("verified against the name, connected to the address");
    assert_eq!(ex.response.status_code(), Some(200));
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].0.as_deref(), Some("pinned.invalid"));
    assert!(
        seen[0]
            .1
            .contains(&format!("\r\nHost: pinned.invalid:{port}\r\n")),
        "{seen:?}"
    );
}

/// L5 re-review: IPv6 hosts are pinned too, with the name in `Host`, or
/// the bracketed address when there is no name.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_pinned_example_request_works_over_ipv6() {
    let Ok(listener) = tokio::net::TcpListener::bind("[::1]:0").await else {
        eprintln!("no IPv6 loopback here; skipped");
        return;
    };
    let port = listener.local_addr().unwrap().port();
    let heads: Arc<std::sync::Mutex<Vec<String>>> = Arc::default();
    let seen = Arc::clone(&heads);
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            let mut got = Vec::new();
            let mut buf = [0u8; 4096];
            while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                match sock.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => got.extend_from_slice(&buf[..n]),
                }
            }
            seen.lock()
                .unwrap()
                .push(String::from_utf8_lossy(&got).into_owned());
            let _ = sock
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
                .await;
        }
    });
    let client = Client::new(ClientConfig::default()).unwrap();
    for (name, want) in [
        (Some("v6.invalid"), format!("v6.invalid:{port}")),
        (None, format!("[::1]:{port}")),
    ] {
        let (host, service) = pinned_host(&["::1"], name, port, false);
        let e = hexe_core::actions::example_request(&host, &service).unwrap();
        assert_eq!(e.target.host, "::1");
        let ex = client
            .send(&e.target, &e.request, &Default::default())
            .await
            .expect("sent to [::1] without resolving");
        assert_eq!(ex.response.status_code(), Some(200));
        let last = heads.lock().unwrap().last().cloned().unwrap_or_default();
        assert!(last.contains(&format!("\r\nHost: {want}\r\n")), "{last}");
    }
}
