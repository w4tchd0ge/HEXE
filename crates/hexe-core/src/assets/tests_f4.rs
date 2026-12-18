//! Playtest F4 store tests: a finished job's results filed into the Map
//! (`store/filed.rs`), and what tool output cannot do to it.
#![allow(clippy::unwrap_used, clippy::expect_used)] // test code: failures should be loud

use super::*;
use crate::jobs::{JobId, JobImport, JobState, JobSummary};
use crate::tools::Discovery;

const SCAN1_XML: &[u8] = include_bytes!("../../tests/fixtures/assets/scan1.xml");

async fn store() -> AssetStore {
    let s = AssetStore::open_in_memory(AssetOptions::default())
        .await
        .unwrap();
    s.import_bytes("scan1.xml", SCAN1_XML.to_vec())
        .await
        .unwrap();
    s
}

fn summary(tool: &str, hosts: &[&str]) -> JobSummary {
    JobSummary {
        id: JobId(0),
        action_id: tool.to_owned(),
        action_version: 1,
        label: tool.to_owned(),
        tool: tool.to_owned(),
        target: hosts.first().copied().unwrap_or_default().to_owned(),
        hosts: hosts.iter().map(|h| (*h).to_owned()).collect(),
        state: JobState::Queued,
        queued: std::time::SystemTime::now(),
        started: None,
        ended: None,
        exit_code: None,
        signal: None,
        timed_out: false,
        display_command: tool.to_owned(),
        scope_decision: crate::tools::Decision::Allowed,
        scope_override: None,
        results: 0,
        truncated: false,
        error: None,
        lines: 0,
        host_id: None,
        service_id: None,
        rerunnable: false,
        urls: None,
        import: None,
    }
}

/// Stores a Jobs-form job of `tool` aimed at `hosts` that ended `state`
/// with `parsed`.
async fn finished(
    s: &AssetStore,
    tool: &str,
    hosts: &[&str],
    state: JobState,
    parsed: Vec<Discovery>,
) -> JobId {
    let id = s
        .insert_job(summary(tool, hosts), Vec::new(), None)
        .await
        .unwrap();
    s.finish_job(
        id,
        FinishedJob {
            state,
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
    id
}

fn url(u: &str) -> Discovery {
    Discovery::Url {
        url: u.to_owned(),
        status: Some(200),
        length: None,
        words: None,
        lines: None,
        content_type: None,
        redirect: None,
    }
}

fn sub(n: &str) -> Discovery {
    Discovery::Subdomain {
        name: n.to_owned(),
        source: None,
    }
}

#[tokio::test]
async fn a_name_known_to_a_scanned_host_is_not_a_new_host() {
    let s = store().await;
    let before = s.hosts().await.unwrap().len();
    // scan1's 192.0.2.10 has the validated name www.example.
    let id = finished(
        &s,
        "subfinder",
        &["example"],
        JobState::Done,
        vec![sub("www.example"), sub("WWW.EXAMPLE"), sub("new.example")],
    )
    .await;
    let f = s.file_job_results(id).await.unwrap().unwrap();
    assert_eq!((f.names, f.hosts_new), (2, 1), "{f:?}");
    assert_eq!(s.hosts().await.unwrap().len(), before + 1);
    // The scanned host keeps its name's source, and gains the job link.
    let www = s
        .hosts()
        .await
        .unwrap()
        .into_iter()
        .find(|h| h.addresses.iter().any(|a| a.to_string() == "192.0.2.10"))
        .unwrap();
    assert!(www
        .hostnames
        .iter()
        .filter(|n| n.name == "www.example")
        .all(|n| n.source != HostnameSource::Job));
    assert_eq!(s.jobs_on_host(www.id, 5).await.unwrap(), vec![id]);
}

#[tokio::test]
async fn what_the_job_was_not_aimed_at_gets_no_host() {
    let s = store().await;
    let before = s.hosts().await.unwrap().len();
    // An address the job was not aimed at, a name above the domain and a
    // look-alike suffix.
    let id = finished(
        &s,
        "ffuf",
        &["app.example"],
        JobState::Done,
        vec![
            url("https://198.51.100.1/x"),
            url("https://example/x"),
            url("https://evilapp.example/x"),
        ],
    )
    .await;
    let f = s.file_job_results(id).await.unwrap().unwrap();
    assert_eq!((f.urls, f.hosts_new, f.skipped), (0, 0, 3), "{f:?}");
    assert!(!f.filed_any());
    assert_eq!(s.hosts().await.unwrap().len(), before);
    let id = finished(
        &s,
        "subfinder",
        &["app.example"],
        JobState::Done,
        vec![sub("evilapp.example"), sub("example"), sub("a.app.example")],
    )
    .await;
    let f = s.file_job_results(id).await.unwrap().unwrap();
    assert_eq!((f.names, f.skipped), (1, 2), "{f:?}");
}

#[tokio::test]
async fn only_done_jobs_with_map_results_are_filed() {
    let s = store().await;
    let failed = finished(
        &s,
        "ffuf",
        &["app.example"],
        JobState::Failed,
        vec![url("https://app.example/a")],
    )
    .await;
    assert_eq!(s.file_job_results(failed).await.unwrap(), None);
    let notes = finished(
        &s,
        "custom",
        &["app.example"],
        JobState::Done,
        vec![Discovery::Note {
            text: "hello".to_owned(),
        }],
    )
    .await;
    assert_eq!(s.file_job_results(notes).await.unwrap(), None);
    // Kept with the job only when filed.
    let ok = finished(
        &s,
        "ffuf",
        &["app.example"],
        JobState::Done,
        vec![url("https://app.example/a")],
    )
    .await;
    s.file_job_results(ok).await.unwrap().unwrap();
    let rows = s.jobs(10).await.unwrap();
    let by = |id: JobId| rows.iter().find(|r| r.id == id).unwrap().import.clone();
    assert_eq!(by(failed), None);
    assert_eq!(by(notes), None);
    assert!(matches!(by(ok), Some(JobImport::Filed(f)) if f.urls == 1));
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(48))]

    /// Whatever a tool printed (URLs, names, hosts, ports), filing never
    /// panics, never errors, and filing it again adds no host and no row.
    #[test]
    fn filing_tool_output_never_panics_and_is_idempotent(
        urls in proptest::collection::vec("(https?://)?[a-zA-Z0-9.:\\[\\]/%@#?-]{0,40}", 0..8),
        names in proptest::collection::vec("[a-zA-Z0-9.*_ -]{0,30}(\\.example)?", 0..8),
        hosts in proptest::collection::vec("[a-z0-9.:\\[\\]]{0,20}", 0..4),
        ports in proptest::collection::vec(proptest::option::of(proptest::prelude::any::<u16>()), 0..4),
    ) {
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        rt.block_on(async {
            let s = store().await;
            let mut parsed: Vec<Discovery> = urls.iter().map(|u| url(u)).collect();
            parsed.extend(names.iter().map(|n| sub(n)));
            for (h, p) in hosts.iter().zip(ports.iter()) {
                parsed.push(Discovery::Tls(Box::new(crate::assets::TlsResult {
                    host: h.clone(),
                    port: *p,
                    ..Default::default()
                })));
                parsed.push(Discovery::Smb(Box::new(crate::assets::SmbResult {
                    host: h.clone(),
                    port: *p,
                    name: Some("x".to_owned()),
                    ..Default::default()
                })));
            }
            let aimed: Vec<&str> = ["example", "192.0.2.10", "www.example"]
                .into_iter()
                .chain(hosts.iter().map(String::as_str))
                .collect();
            let id = finished(&s, "custom", &aimed, JobState::Done, parsed).await;
            let first = s.file_job_results(id).await.unwrap();
            let hosts_after = s.hosts().await.unwrap().len();
            let services_after = s.services(None).await.unwrap().len();
            let second = s.file_job_results(id).await.unwrap();
            assert_eq!(s.hosts().await.unwrap().len(), hosts_after);
            assert_eq!(s.services(None).await.unwrap().len(), services_after);
            if let (Some(a), Some(b)) = (first, second) {
                assert_eq!((a.urls, a.names, a.tls, a.smb), (b.urls, b.names, b.tls, b.smb));
                assert_eq!((b.hosts_new, b.services_new), (0, 0));
            }
        });
    }
}
