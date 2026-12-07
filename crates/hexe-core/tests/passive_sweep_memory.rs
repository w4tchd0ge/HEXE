//! SC2 review round (plan §19 nit), written first by QA: the retroactive
//! passive sweep pages the history **by bytes**, not by a fixed 200 rows,
//! so peak memory stays bounded however large the stored bodies are.
//!
//! Its own test binary (one test, one process) so the process's peak
//! resident set (`VmHWM`, reset through `/proc/self/clear_refs`) measures
//! this sweep alone. Linux only; elsewhere the test is a no-op.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[cfg(target_os = "linux")]
mod linux {
    use hexe_core::history::{HistoryStore, NewEntry, StoreOptions, ToolSource};
    use hexe_core::http::HttpMessage;
    use hexe_core::net::{Scheme, Target};
    use hexe_core::scanner::PassiveRunner;
    use hexe_core::scope::{Scope, ScopeRule, SharedScope};

    /// Rows of 1 MiB responses (distinct, so the blob store cannot dedupe
    /// them): a 200-row page holds all of them at once.
    const ROWS: usize = 120;
    const BODY: usize = 1 << 20;
    /// What a byte-paged sweep may add to the peak (one page plus the
    /// message being judged); a 200-row page adds ≥ 120 MiB here.
    const BUDGET: u64 = 48 << 20;

    fn status_kib(field: &str) -> u64 {
        let s = std::fs::read_to_string("/proc/self/status").expect("status");
        s.lines()
            .find(|l| l.starts_with(field))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|v| v.parse().ok())
            .unwrap_or_else(|| panic!("no {field} in /proc/self/status"))
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_sweep_over_large_bodies_keeps_peak_memory_bounded() {
        let dir = tempfile::tempdir().expect("dir");
        let store = HistoryStore::open(dir.path().join("history.sqlite"), StoreOptions::default())
            .await
            .expect("store");
        for chunk in 0..ROWS / 10 {
            let rows = (0..10)
                .map(|j| {
                    let i = chunk * 10 + j;
                    let mut body = format!("row {i:06} ").into_bytes();
                    body.resize(BODY, b'a' + (i % 26) as u8);
                    let mut resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {BODY}\r\n\r\n"
                    )
                    .into_bytes();
                    resp.extend_from_slice(&body);
                    NewEntry::new(
                        ToolSource::Proxy,
                        Target::new(Scheme::Https, "shop.test", 443),
                        HttpMessage::request(
                            format!("GET /{i} HTTP/1.1\r\nHost: shop.test\r\n\r\n").into_bytes(),
                        ),
                        Some(HttpMessage::response(resp)),
                    )
                })
                .collect();
            store.insert(rows).await.expect("insert");
        }
        // No checks: what the sweep costs is the paging itself.
        let runner = PassiveRunner::new().with_scope(SharedScope::new(
            Scope::new().include(ScopeRule::host("shop.test").expect("rule")),
        ));
        let before = status_kib("VmRSS:") << 10;
        if std::fs::write("/proc/self/clear_refs", "5").is_err() {
            eprintln!("skipped: /proc/self/clear_refs is not writable");
            return;
        }
        let report = runner.sweep(&store).await.expect("sweep");
        assert_eq!(report.rows, ROWS as u64, "HARNESS ERROR: rows swept");
        let peak = status_kib("VmHWM:") << 10;
        let grew = peak.saturating_sub(before);
        assert!(
            grew <= BUDGET,
            "paging: the sweep raised the peak by {} MiB over {ROWS} rows of 1 MiB (budget {} MiB; pages are 200 rows, not bytes)",
            grew >> 20,
            BUDGET >> 20
        );
    }
}
