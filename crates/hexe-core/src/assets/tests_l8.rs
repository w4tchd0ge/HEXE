//! L8 asset store tests: ffuf JSON run outside hexe, filed by origin;
//! unknown origins asked about, added or skipped; batches.
#![allow(clippy::unwrap_used, clippy::expect_used)] // test code: failures should be loud

use super::*;
use crate::jobs::JobId;

const SCAN1_XML: &[u8] = include_bytes!("../../tests/fixtures/assets/scan1.xml");
const SCAN1_GNMAP: &[u8] = include_bytes!("../../tests/fixtures/assets/scan1.gnmap");
/// A real-format ffuf v2 report (`-of json`): www.example (a validated
/// name of scan1's 192.0.2.10) on 443, 192.0.2.10 on 80, app.test (no
/// service) and one URL that fails validation; secrets in the command.
const FFUF_WWW: &[u8] = include_bytes!("../../tests/fixtures/assets/ffuf_www.json");

async fn store() -> AssetStore {
    AssetStore::open_in_memory(AssetOptions::default())
        .await
        .unwrap()
}

fn done(o: SetOutcome) -> BatchOutcome {
    match o {
        SetOutcome::Done(b) => b,
        SetOutcome::Ask(a) => panic!("unexpected question {a:?}"),
    }
}

fn write(dir: &std::path::Path, name: &str, bytes: &[u8]) -> std::path::PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, bytes).unwrap();
    p
}

async fn urls_of(s: &AssetStore, port: u16) -> Vec<DiscoveredUrl> {
    let svc = s
        .services(None)
        .await
        .unwrap()
        .into_iter()
        .find(|v| v.port == port && v.proto == Proto::Tcp)
        .unwrap();
    s.discovered_urls(svc.id).await.unwrap()
}

/// A real ffuf JSON file imports: hits filed by origin under the matching
/// services, the unknown origin asked about first, the command line kept
/// masked, the same file again a duplicate.
#[tokio::test]
async fn a_real_ffuf_report_imports_by_origin() {
    let s = store().await;
    s.import_bytes("scan1.xml", SCAN1_XML.to_vec())
        .await
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let f = write(dir.path(), "ffuf_www.json", FFUF_WWW);
    // Ask first: one unknown origin, nothing imported yet.
    let SetOutcome::Ask(ask) = s.import_spec(&f, OriginPolicy::Ask).await.unwrap() else {
        panic!("expected a question");
    };
    assert_eq!(ask.len(), 1);
    assert_eq!(ask[0].label(), "https://app.test:443");
    assert_eq!(ask[0].urls, 2);
    assert_eq!(s.imports().await.unwrap().len(), 1, "nothing imported");
    // Skip it.
    let b = done(s.import_spec(&f, OriginPolicy::skip_all()).await.unwrap());
    let [FileOutcome::Imported(r)] = b.files.as_slice() else {
        panic!("{b:?}");
    };
    assert_eq!(r.format, ImportFormat::FfufJson);
    assert_eq!(r.file_name, "ffuf_www.json");
    let c = r.counts;
    assert_eq!((c.urls_kept, c.urls_services), (4, 2));
    assert_eq!((c.urls_invalid, c.urls_skipped, c.urls_capped), (1, 2, 0));
    assert_eq!((c.hosts_new, c.services_new), (0, 0));
    assert_eq!(r.skipped_origins.len(), 1);
    assert_eq!(r.skipped_origins[0].origin, "https://app.test:443");
    assert_eq!(r.skipped_origins[0].urls, 2);
    // The command line is kept, its secrets masked.
    let args = r.nmap_args.as_deref().unwrap();
    assert!(
        args.starts_with("ffuf -u https://www.example/FUZZ"),
        "{args}"
    );
    for secret in ["s3cr3t-token", "deadbeef"] {
        assert!(!args.contains(secret), "{args}");
    }
    // Filed: 3 on 443 (by name), 1 on 80 (by address), with the import.
    let on443 = urls_of(&s, 443).await;
    assert_eq!(on443.len(), 3);
    assert!(on443
        .iter()
        .all(|u| u.import_id == Some(r.id) && u.job_id.is_none()));
    let admin = on443.iter().find(|u| u.url.ends_with("/admin")).unwrap();
    assert_eq!(admin.status, Some(301));
    assert_eq!(
        admin.redirect.as_deref(),
        Some("https://www.example/admin/")
    );
    assert_eq!(urls_of(&s, 80).await.len(), 1);
    // Stored and read back the same.
    let back = s.imports().await.unwrap();
    assert_eq!(back.last(), Some(r));
    // The same bytes again: a duplicate, no question.
    let b = done(s.import_spec(&f, OriginPolicy::Ask).await.unwrap());
    assert!(matches!(b.files.as_slice(), [FileOutcome::Duplicate(_)]));
}

/// "Add as service": the unknown origin becomes a host and a service
/// (source `ffuf import`, `https` over TLS), and its hits are filed.
#[tokio::test]
async fn an_added_origin_becomes_a_host_and_service() {
    let s = store().await;
    s.import_bytes("scan1.xml", SCAN1_XML.to_vec())
        .await
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let f = write(dir.path(), "ffuf_www.json", FFUF_WWW);
    let add = OriginPolicy::Decided {
        add: vec![("app.test".to_owned(), 443)],
    };
    let b = done(s.import_spec(&f, add).await.unwrap());
    let r = b.imported().next().unwrap().clone();
    assert_eq!((r.counts.hosts_new, r.counts.services_new), (1, 1));
    assert_eq!((r.counts.urls_kept, r.counts.urls_skipped), (6, 0));
    assert!(r.skipped_origins.is_empty());
    let hosts = s.hosts().await.unwrap();
    let h = hosts
        .iter()
        .find(|h| h.hostnames.iter().any(|n| n.name == "app.test"))
        .unwrap();
    assert!(h.addresses.is_empty());
    let n = &h.hostnames[0];
    assert!(n.validated && n.source == HostnameSource::Import);
    let svc = s.services(Some(h.id)).await.unwrap();
    let [v] = svc.as_slice() else {
        panic!("{svc:?}")
    };
    assert_eq!(
        (v.port, v.proto, v.state.as_str()),
        (443, Proto::Tcp, "open")
    );
    assert_eq!(v.name.as_deref(), Some("https"));
    assert_eq!(v.tunnel, Some(Tunnel::Ssl));
    assert_eq!(v.source.as_deref(), Some("ffuf import"));
    assert!(v.seen_in_last_import);
    assert_eq!(s.discovered_urls(v.id).await.unwrap().len(), 2);
    // A later nmap scan of the name's host is the newer word on it.
    assert_eq!(s.observations(v.id).await.unwrap().len(), 1);
}

/// An added origin whose address a scanned host owns gets the service on
/// that host, which keeps its scans' "last import".
#[tokio::test]
async fn an_added_origin_on_a_known_address_joins_its_host() {
    let s = store().await;
    s.import_bytes("scan1.xml", SCAN1_XML.to_vec())
        .await
        .unwrap();
    let doc = br#"{"commandline":"ffuf -u http://192.0.2.10:8443/FUZZ","results":[
        {"url":"http://192.0.2.10:8443/a","status":200},
        {"url":"http://192.0.2.10:8443/b","status":200}]}"#;
    let dir = tempfile::tempdir().unwrap();
    let f = write(dir.path(), "k.json", doc);
    let SetOutcome::Ask(ask) = s.import_spec(&f, OriginPolicy::Ask).await.unwrap() else {
        panic!()
    };
    assert_eq!(ask[0].label(), "http://192.0.2.10:8443");
    let add = OriginPolicy::Decided {
        add: vec![ask[0].key()],
    };
    let r = done(s.import_spec(&f, add).await.unwrap());
    let r = r.imported().next().unwrap().clone();
    assert_eq!((r.counts.hosts_new, r.counts.services_new), (0, 1));
    let hosts = s.hosts().await.unwrap();
    let h = hosts
        .iter()
        .find(|h| h.addresses.iter().any(|a| a.to_string() == "192.0.2.10"))
        .unwrap();
    let v = s
        .services(Some(h.id))
        .await
        .unwrap()
        .into_iter()
        .find(|v| v.port == 8443)
        .unwrap();
    assert!(v.seen_in_last_import, "the host's scans still speak for it");
    assert_eq!(v.tunnel, None);
}

/// Hostile JSON: wrong types, partial documents, deep nesting and a huge
/// result list are refused or capped cleanly, never a panic; nothing is
/// half-imported.
#[tokio::test]
async fn hostile_ffuf_json_is_refused_or_capped() {
    let s = store().await;
    s.import_bytes("scan1.xml", SCAN1_XML.to_vec())
        .await
        .unwrap();
    // Partial: cut mid-document.
    let cut = &FFUF_WWW[..FFUF_WWW.len() / 2];
    let e = s.import_bytes("cut.json", cut.to_vec()).await.unwrap_err();
    assert!(
        e.to_string().starts_with("cannot read this ffuf JSON"),
        "{e}"
    );
    // Wrong types: results not an array.
    let e = s
        .import_bytes(
            "t.json",
            br#"{"commandline":"ffuf","results":{"url":1}}"#.to_vec(),
        )
        .await
        .unwrap_err();
    assert!(matches!(e, AssetsError::Parse(_)), "{e}");
    // Wrong-typed command line and fields: imported, counted invalid.
    let r = s
        .import_bytes(
            "w.json",
            br#"{"commandline":["x"],"results":[{"url":5},{"url":"http://192.0.2.10/ok","status":"200"},{"url":"http://192.0.2.10/ok2","status":200}]}"#.to_vec(),
        )
        .await
        .unwrap();
    let r = r.record();
    assert_eq!(r.nmap_args, None);
    assert_eq!((r.counts.urls_kept, r.counts.urls_invalid), (1, 2));
    // Deep nesting where a hit belongs: rejected, no stack overflow.
    let deep = format!(
        "{{\"commandline\":\"ffuf\",\"results\":[{}{}]}}",
        "[".repeat(50_000),
        "]".repeat(50_000)
    );
    let r = s.import_bytes("deep.json", deep.into_bytes()).await;
    match r {
        Ok(o) => assert_eq!(o.record().counts.urls_invalid, 1),
        Err(e) => assert!(matches!(e, AssetsError::Parse(_)), "{e}"),
    }
    // Huge: more hits than the parser keeps.
    let hit = r#"{"url":"http://192.0.2.10/h","status":200}"#;
    let doc = format!(
        "{{\"commandline\":\"ffuf\",\"results\":[{}]}}",
        vec![hit; crate::tools::MAX_FFUF_HITS + 3].join(",")
    );
    let r = s.import_bytes("huge.json", doc.into_bytes()).await.unwrap();
    assert_eq!(r.record().counts.urls_capped, 3);
    assert_eq!(r.record().counts.urls_kept, 1, "one URL, upserted");
    // A file over the store's size cap is refused before parsing.
    let small = AssetStore::open_in_memory(AssetOptions {
        max_file: 64,
        ..AssetOptions::default()
    })
    .await
    .unwrap();
    let e = small
        .import_bytes("big.json", FFUF_WWW.to_vec())
        .await
        .unwrap_err();
    assert!(matches!(e, AssetsError::TooLarge { .. }), "{e}");
}

/// A glob imports as one batch; `-oA` takes .xml and .gnmap and skips
/// .nmap with a note; a broken file in a batch is reported, not fatal.
#[tokio::test]
async fn batches_import_file_by_file() {
    let s = store().await;
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    write(d, "web.xml", SCAN1_XML);
    write(d, "web.gnmap", SCAN1_GNMAP);
    write(
        d,
        "web.nmap",
        b"# Nmap 7.94 scan initiated x as: nmap -oA web 192.0.2.10\nNmap scan report for 192.0.2.10\n",
    );
    let b = done(
        s.import_spec(d.join("web"), OriginPolicy::Ask)
            .await
            .unwrap(),
    );
    assert_eq!(b.imported().count(), 2);
    assert_eq!(b.skipped(), 1);
    let FileOutcome::Skipped(n) = b.files.last().unwrap() else {
        panic!("{b:?}")
    };
    assert_eq!(n.name, "web.nmap");
    // A glob with a broken file and a duplicate.
    write(d, "late.xml", b"<?xml version=\"1.0\"?><nmaprun");
    let b = done(
        s.import_spec(d.join("*.xml"), OriginPolicy::Ask)
            .await
            .unwrap(),
    );
    assert_eq!((b.failed(), b.duplicates()), (1, 1), "{b:?}");
    let FileOutcome::Failed { name, reason } = &b.files[0] else {
        panic!("{b:?}")
    };
    assert_eq!(name, "late.xml");
    assert!(reason.starts_with("cannot read this nmap XML"), "{reason}");
    // A single file's error is the import's own.
    assert!(matches!(
        s.import_spec(d.join("late.xml"), OriginPolicy::Ask).await,
        Err(AssetsError::Parse(_))
    ));
    assert!(matches!(
        s.import_spec(d.join("*.none"), OriginPolicy::Ask).await,
        Err(AssetsError::NoMatch(_))
    ));
}

/// L1/L4 UX request: a job's "N for another host" names the hosts.
#[tokio::test]
async fn a_jobs_foreign_hits_name_their_hosts() {
    use crate::jobs::{JobState, JobSummary};
    use crate::tools::Discovery;
    let s = store().await;
    s.import_bytes("scan1.xml", SCAN1_XML.to_vec())
        .await
        .unwrap();
    let svc = s
        .services(None)
        .await
        .unwrap()
        .into_iter()
        .find(|v| v.port == 80)
        .unwrap();
    let job = JobSummary {
        id: JobId(0),
        action_id: "http.ffuf".to_owned(),
        action_version: 1,
        label: "ffuf".to_owned(),
        tool: "ffuf".to_owned(),
        target: "http://192.0.2.10/FUZZ".to_owned(),
        hosts: Vec::new(),
        state: JobState::Queued,
        queued: std::time::SystemTime::now(),
        started: None,
        ended: None,
        exit_code: None,
        signal: None,
        timed_out: false,
        display_command: "ffuf".to_owned(),
        scope_decision: crate::tools::Decision::Allowed,
        scope_override: None,
        results: 0,
        truncated: false,
        error: None,
        lines: 0,
        host_id: Some(svc.host_id),
        service_id: Some(svc.id),
        rerunnable: false,
        urls: None,
        import: None,
    };
    let id = s.insert_job(job, Vec::new(), None).await.unwrap();
    let url = |u: &str| Discovery::Url {
        url: u.to_owned(),
        status: Some(200),
        length: None,
        words: None,
        lines: None,
        content_type: None,
        redirect: None,
    };
    let parsed = vec![
        url("http://192.0.2.10/ok"),
        url("http://other.test/a"),
        url("http://other.test/b"),
        url("https://192.0.2.10/c"),
    ];
    let t = s
        .finish_job(
            id,
            FinishedJob {
                state: JobState::Done,
                ended_us: 1,
                exit_code: Some(0),
                signal: None,
                timed_out: false,
                cancelled: false,
                error: None,
                output: StoredBlob::default(),
                transcript: StoredBlob::default(),
                parsed,
                truncated: false,
            },
        )
        .await
        .unwrap();
    assert_eq!((t.kept, t.foreign), (1, 3));
    let names: Vec<_> = t
        .foreign_hosts
        .iter()
        .map(|o| (o.origin.as_str(), o.urls))
        .collect();
    assert_eq!(names, [("other.test:80", 2), ("192.0.2.10:443", 1)]);
    // Read back with the service's tally and the job's summary.
    let back = s.url_tally(svc.id).await.unwrap().unwrap();
    assert_eq!(back.foreign_hosts, t.foreign_hosts);
    assert_eq!(back.job_id, Some(JobId(id.0)));
}

// ---- QA (L8 review) -----------------------------------------------------------

/// QA-350: an imported ffuf report's command line holds no secret anywhere
/// in the project database (file and WAL), whatever form ffuf recorded it
/// in; hit URLs with a password in them are refused, not stored.
#[tokio::test]
async fn no_ffuf_secret_reaches_the_database() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("assets.sqlite");
    let s = AssetStore::open(&db, AssetOptions::default())
        .await
        .unwrap();
    s.import_bytes("scan1.xml", SCAN1_XML.to_vec())
        .await
        .unwrap();
    let line = "ffuf -u https://admin:CANARY-a@www.example/FUZZ?key=CANARY-b \
        -H X-Session-Token: CANARY-c -H Authorization: Bearer -CANARY-d \
        -H=Proxy-Authorization: Basic CANARY-e -b=sid=CANARY-f -cookie a=CANARY-g \
        -d user=admin&pass=CANARY-h -x http://u:CANARY-i@127.0.0.1:8080 \
        -H 'X-Api-Key: CANARY-j' -w /l.txt -of json -o o.json";
    let doc = serde_json::json!({
        "commandline": line,
        "config": {"headers": {"Authorization": "Bearer CANARY-k"}, "data": "pass=CANARY-l"},
        "results": [
            {"url": "https://www.example/a", "status": 200},
            {"url": "https://admin:CANARY-m@www.example/b", "status": 200},
        ],
    });
    let f = write(dir.path(), "ffuf.json", doc.to_string().as_bytes());
    let b = done(s.import_spec(&f, OriginPolicy::skip_all()).await.unwrap());
    let r = b.imported().next().unwrap().clone();
    let args = r.nmap_args.clone().unwrap();
    assert!(!args.contains("CANARY"), "{args}");
    assert!(args.contains("-w /l.txt -of json -o o.json"), "{args}");
    assert_eq!((r.counts.urls_kept, r.counts.urls_invalid), (1, 1));
    drop(s);
    for entry in std::fs::read_dir(dir.path()).unwrap() {
        let p = entry.unwrap().path();
        if p == f {
            continue;
        }
        let bytes = std::fs::read(&p).unwrap();
        assert!(
            !bytes.windows(6).any(|w| w == b"CANARY"),
            "a secret in {}",
            p.display()
        );
    }
}

/// Thousands of unknown origins: at most `MAX_ASK_ORIGINS` are asked
/// about, the biggest first; "Skip all" (nothing to add) skips every one,
/// asked or not, and creates no host or service.
#[tokio::test]
async fn thousands_of_origins_are_capped_and_skip_all_skips_them_all() {
    let s = store().await;
    s.import_bytes("scan1.xml", SCAN1_XML.to_vec())
        .await
        .unwrap();
    let hosts_before = s.hosts().await.unwrap().len();
    let services_before = s.services(None).await.unwrap().len();
    let mut results = Vec::new();
    for i in 0..3000u32 {
        results.push(serde_json::json!({
            "url": format!("http://o{i}.test:{}/x", 1000 + i % 7),
            "status": 200,
        }));
    }
    // One origin bigger than the rest, asked first.
    for _ in 0..5 {
        results.push(serde_json::json!({"url": "https://big.test/y", "status": 200}));
    }
    let doc = serde_json::json!({"commandline": "ffuf", "results": results});
    let dir = tempfile::tempdir().unwrap();
    let f = write(dir.path(), "many.json", doc.to_string().as_bytes());
    let SetOutcome::Ask(ask) = s.import_spec(&f, OriginPolicy::Ask).await.unwrap() else {
        panic!("expected a question");
    };
    assert_eq!(ask.len(), crate::assets::batch::MAX_ASK_ORIGINS);
    assert_eq!(ask[0].label(), "https://big.test:443");
    assert_eq!(ask[0].urls, 5);
    let b = done(s.import_spec(&f, OriginPolicy::skip_all()).await.unwrap());
    let r = b.imported().next().unwrap();
    assert_eq!(r.counts.urls_kept, 0);
    assert_eq!(r.counts.urls_skipped, 3005);
    assert_eq!((r.counts.hosts_new, r.counts.services_new), (0, 0));
    assert!(r.skipped_origins.len() <= crate::assets::model::MAX_NAMED_ORIGINS);
    assert_eq!(s.hosts().await.unwrap().len(), hosts_before);
    assert_eq!(s.services(None).await.unwrap().len(), services_before);
}

/// Hostile hit URLs: port 0 / 65536 / leading zero, control characters,
/// raw IDN, userinfo, other schemes: counted invalid, never asked about,
/// never a host. Punycode is an ordinary name.
#[tokio::test]
async fn hostile_hit_urls_are_counted_invalid() {
    let s = store().await;
    let bad = [
        "http://a.test:0/x",
        "http://a.test:65536/x",
        "http://a.test:080/x",
        "http://a.test:99999999999999999999/x",
        "http://a\u{7}.test/x",
        "http://a.test/x\u{1b}[2J",
        "http://b\u{fc}cher.test/x",
        "http://\u{202e}evil.test/x",
        "http://u:p@a.test/x",
        "ftp://a.test/x",
        "http://[::1/x",
        "http:///x",
    ];
    let mut results: Vec<_> = bad
        .iter()
        .map(|u| serde_json::json!({"url": u, "status": 200}))
        .collect();
    results.push(serde_json::json!({"url": "http://xn--bcher-kva.test:65535/ok", "status": 200}));
    let doc = serde_json::json!({"commandline": "ffuf", "results": results});
    let dir = tempfile::tempdir().unwrap();
    let f = write(dir.path(), "bad.json", doc.to_string().as_bytes());
    let SetOutcome::Ask(ask) = s.import_spec(&f, OriginPolicy::Ask).await.unwrap() else {
        panic!("expected a question");
    };
    let labels: Vec<String> = ask.iter().map(|o| o.label()).collect();
    assert_eq!(labels, ["http://xn--bcher-kva.test:65535"]);
    let add = OriginPolicy::Decided {
        add: vec![ask[0].key()],
    };
    let b = done(s.import_spec(&f, add).await.unwrap());
    let r = b.imported().next().unwrap();
    assert_eq!(r.counts.urls_invalid as usize, bad.len());
    assert_eq!((r.counts.urls_kept, r.counts.hosts_new), (1, 1));
    let hosts = s.hosts().await.unwrap();
    assert_eq!(hosts.len(), 1);
    assert_eq!(hosts[0].hostnames[0].name, "xn--bcher-kva.test");
}

/// QA-352: a batch's unknown origins are merged by key, not by a linear
/// search per origin (quadratic: 8 × 10 000 origins took minutes of a
/// blocking thread). Counts add up across files.
#[tokio::test]
async fn a_batchs_many_origins_merge_in_linear_time() {
    let s = store().await;
    let dir = tempfile::tempdir().unwrap();
    let n = crate::tools::MAX_FFUF_HITS;
    for name in ["a", "b", "c", "d", "e", "f", "g", "h"] {
        let results: Vec<_> = (0..n)
            .map(|i| {
                serde_json::json!({
                    "url": format!("http://h{}.o{}.test:{}/x", i % 100, i / 100, 1000 + i % 3),
                    "status": 200,
                })
            })
            .collect();
        let doc = serde_json::json!({"commandline": format!("ffuf {name}"), "results": results});
        write(
            dir.path(),
            &format!("{name}.json"),
            doc.to_string().as_bytes(),
        );
    }
    let started = std::time::Instant::now();
    let SetOutcome::Ask(ask) = s
        .import_spec(dir.path().join("*.json"), OriginPolicy::Ask)
        .await
        .unwrap()
    else {
        panic!("expected a question");
    };
    assert_eq!(ask.len(), crate::assets::batch::MAX_ASK_ORIGINS);
    assert!(ask.iter().all(|o| o.urls == 8), "{ask:?}");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(30),
        "{:?}",
        started.elapsed()
    );
}

/// L8 UX review 4: "Import again" re-reads an ffuf report imported
/// before: its unknown origins are asked about again, an added one is
/// filed, and the same Imports row is reused with its counts replaced.
#[tokio::test]
async fn an_ffuf_report_imports_again_under_its_own_row() {
    let s = store().await;
    s.import_bytes("scan1.xml", SCAN1_XML.to_vec())
        .await
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let f = write(dir.path(), "ffuf_www.json", FFUF_WWW);
    let first = done(s.import_spec(&f, OriginPolicy::skip_all()).await.unwrap());
    let first = first.imported().next().unwrap().clone();
    assert_eq!(first.counts.urls_skipped, 2);
    // Plain import: a duplicate, nothing asked.
    let b = done(s.import_spec(&f, OriginPolicy::Ask).await.unwrap());
    assert!(matches!(b.files.as_slice(), [FileOutcome::Duplicate(_)]));
    // Again: asked once more.
    let SetOutcome::Ask(ask) = s.import_spec_again(&f, OriginPolicy::Ask).await.unwrap() else {
        panic!("expected a question");
    };
    assert_eq!(ask[0].label(), "https://app.test:443");
    let add = OriginPolicy::Decided {
        add: vec![ask[0].key()],
    };
    let b = done(s.import_spec_again(&f, add).await.unwrap());
    let again = b.imported().next().unwrap().clone();
    assert_eq!(again.id, first.id, "the same row");
    assert_eq!(
        (again.counts.urls_skipped, again.counts.services_new),
        (0, 1)
    );
    assert!(again.skipped_origins.is_empty());
    assert_eq!(s.imports().await.unwrap().len(), 2, "scan1 + ffuf");
    // A scan again stays a duplicate.
    let x = write(dir.path(), "scan1.xml", SCAN1_XML);
    let b = done(s.import_spec_again(&x, OriginPolicy::Ask).await.unwrap());
    assert!(matches!(b.files.as_slice(), [FileOutcome::Duplicate(_)]));
}

/// U8 (`map.md` G5): one bounded read of every discovered URL, each with
/// its source label (`ffuf import` for an import's hits), capped with a
/// "more" flag.
#[tokio::test]
async fn discovered_nodes_carry_their_source_and_stop_at_the_cap() {
    let s = store().await;
    s.import_bytes("scan1.xml", SCAN1_XML.to_vec())
        .await
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let f = write(dir.path(), "ffuf_www.json", FFUF_WWW);
    done(s.import_spec(&f, OriginPolicy::skip_all()).await.unwrap());
    let (all, more) = s.discovered_nodes(100).await.unwrap();
    assert_eq!(all.len(), 4);
    assert!(!more);
    assert!(all.iter().all(|n| n.source == "ffuf import"));
    let admin = all.iter().find(|n| n.path == "/admin").unwrap();
    assert_eq!(admin.status, Some(301));
    assert_eq!(admin.origin.host, "www.example");
    let (two, more) = s.discovered_nodes(2).await.unwrap();
    assert_eq!(two.len(), 2);
    assert!(more);
    let (none, more) = s.discovered_nodes(0).await.unwrap();
    assert!(none.is_empty() && more);
}
