//! [`AssetsEvent`]: sent after an import and after a job's results were
//! linked, once the write is committed and readable (EG2).

use super::*;
use crate::jobs::{JobId, JobState, JobSummary};
use crate::tools::Discovery;

const SCAN: &[u8] = br#"<?xml version="1.0"?>
<nmaprun scanner="nmap" args="nmap 192.0.2.10" start="1700000000" version="7.94">
<host starttime="1700000000" endtime="1700000100"><status state="up"/>
<address addr="192.0.2.10" addrtype="ipv4"/>
<ports><port protocol="tcp" portid="80"><state state="open"/><service name="http"/></port></ports>
</host></nmaprun>"#;

async fn store() -> AssetStore {
    AssetStore::open_in_memory(AssetOptions::default())
        .await
        .unwrap()
}

fn job(svc: &Service) -> JobSummary {
    JobSummary {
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
    }
}

#[tokio::test]
async fn an_event_follows_an_import_once_it_is_readable() {
    let s = store().await;
    let mut events = s.subscribe();
    let start = s.generation();
    s.import_bytes("scan.xml", SCAN.to_vec()).await.unwrap();
    let AssetsEvent::Changed { generation } = events.try_recv().expect("an event");
    assert_eq!(generation, s.generation());
    assert!(generation > start);
    // Whoever hears the event can read the change: it was sent after the
    // commit, with the connection lock released.
    assert_eq!(s.hosts().await.unwrap().len(), 1);
    assert!(events.try_recv().is_err(), "one event per write");
    // Reads move nothing.
    assert_eq!(s.generation(), generation);
}

#[tokio::test]
async fn an_event_follows_a_job_result_link() {
    let s = store().await;
    s.import_bytes("scan.xml", SCAN.to_vec()).await.unwrap();
    let svc = s.services(None).await.unwrap().remove(0);
    let id = s.insert_job(job(&svc), Vec::new(), None).await.unwrap();
    let mut events = s.subscribe();
    let before = s.generation();
    let tally = s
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
                parsed: vec![Discovery::Url {
                    url: "http://192.0.2.10/admin".to_owned(),
                    status: Some(200),
                    length: None,
                    words: None,
                    lines: None,
                    content_type: None,
                    redirect: None,
                }],
                truncated: false,
            },
        )
        .await
        .unwrap();
    assert_eq!(tally.kept, 1);
    let AssetsEvent::Changed { generation } = events.try_recv().expect("an event");
    assert!(generation > before);
    // The linked hit is readable when the event is heard.
    assert_eq!(s.discovered_urls(svc.id).await.unwrap().len(), 1);
}

/// QA (EG2 review): a writer whose future is dropped after the blocking
/// write started still commits; the counter must move with it, or the
/// entity-graph world would go on serving the rows from before the write.
#[tokio::test]
async fn a_write_whose_caller_gave_up_still_moves_the_generation() {
    let s = store().await;
    let mut events = s.subscribe();
    let before = s.generation();
    // Polled once (the blocking write is spawned), then dropped (in all but
    // a freak schedule where the write already ended at the first poll).
    let _ = tokio::time::timeout(
        std::time::Duration::ZERO,
        s.import_bytes("scan.xml", SCAN.to_vec()),
    )
    .await;
    let event = tokio::time::timeout(std::time::Duration::from_secs(10), events.recv())
        .await
        .expect("the write was announced")
        .expect("an event");
    let AssetsEvent::Changed { generation } = event;
    assert!(generation > before);
    assert_eq!(s.generation(), generation);
    assert_eq!(s.hosts().await.unwrap().len(), 1, "and it committed");
}

#[tokio::test]
async fn two_stores_never_report_the_same_generation() {
    let (a, b) = (store().await, store().await);
    assert_ne!(a.generation(), b.generation());
    // A clone is the same store.
    assert_eq!(a.clone().generation(), a.generation());
}
