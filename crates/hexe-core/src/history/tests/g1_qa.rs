//! QA review [G1]: the `hexe_in_scope()` SQL function agrees with
//! [`Scope::is_in_scope`] row by row, and its cost on 100k rows.

use proptest::prelude::*;

use super::*;
use crate::scope::{Scope, ScopeRule, SharedScope, UrlParts};

const HOSTS: [&str; 5] = ["a.example", "b.a.example", "10.0.0.5", "[::1]", "x.test"];
const PATHS: [&str; 10] = [
    "/",
    "/api",
    "/api/v1?x=1",
    "/apiv2",
    "/admin/../api",
    "/%61pi/x",
    "/a;b=c/api",
    "/static/a.css",
    "/logout#f",
    "/é/ü?q",
];
const RULES: [(&str, &str, &str); 9] = [
    ("a.example", "", ""),
    ("*.a.example", "", ""),
    ("10.0.0.0/24", "", ""),
    ("::1", "", ""),
    ("re:.*\\.test", "", ""),
    ("", "/api", ""),
    ("", "re:/api(/.*)?", ""),
    ("a.example", "/static", "443"),
    ("", "/logout", "80"),
];

fn rule(i: usize, enabled: bool) -> ScopeRule {
    let (host, path, port) = RULES[i % RULES.len()];
    ScopeRule::host(host)
        .unwrap()
        .with_path(path)
        .unwrap()
        .with_ports(port)
        .unwrap()
        .enabled(enabled)
}

fn arb_scope() -> impl Strategy<Value = Scope> {
    let rules = || proptest::collection::vec((0..RULES.len(), any::<bool>()), 0..4);
    (rules(), rules()).prop_map(|(inc, exc)| Scope {
        include: inc.into_iter().map(|(i, e)| rule(i, e)).collect(),
        exclude: exc.into_iter().map(|(i, e)| rule(i, e)).collect(),
    })
}

/// `(scheme, host, port, path)` rows.
fn arb_rows() -> impl Strategy<Value = Vec<(bool, usize, u16, usize)>> {
    proptest::collection::vec(
        (
            any::<bool>(),
            0..HOSTS.len(),
            prop_oneof![Just(80u16), Just(443), Just(8443)],
            0..PATHS.len(),
        ),
        1..24,
    )
}

fn entry_of(i: u64, https: bool, host: &str, port: u16, path: &str) -> NewEntry {
    let scheme = if https { Scheme::Https } else { Scheme::Http };
    let mut x = exchange_raw(
        i,
        scheme,
        host,
        format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n").as_bytes(),
        Some(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n"),
    );
    x.target = Target::new(scheme, host, port);
    NewEntry::from_exchange(x)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    /// Every row the filter keeps is one `Scope::is_in_scope` keeps (and
    /// vice versa), under both empty-scope rules.
    #[test]
    fn sql_in_scope_agrees_with_scope(scope in arb_scope(), rows in arb_rows(), everything in any::<bool>()) {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let store = mem().await;
            let entries: Vec<NewEntry> = rows
                .iter()
                .enumerate()
                .map(|(i, &(https, h, port, p))| entry_of(i as u64 + 1, https, HOSTS[h], port, PATHS[p]))
                .collect();
            let stored = store.insert(entries).await.unwrap();
            let shared = SharedScope::new(scope.clone());
            store.set_scope(shared, everything);
            let got = ids(&store, HistoryQuery { in_scope_only: true, ..HistoryQuery::default() }).await;
            let want: Vec<i64> = stored
                .iter()
                .filter(|s| {
                    let url = UrlParts::new(s.scheme, &s.host, s.port, &s.url);
                    if everything {
                        scope.in_scope_or_everything(&url)
                    } else {
                        scope.is_in_scope(&url)
                    }
                })
                .map(|s| s.id.0)
                .collect();
            let mut want = want;
            want.sort_unstable_by(|a, b| b.cmp(a));
            let mut got = got;
            got.sort_unstable_by(|a, b| b.cmp(a));
            prop_assert_eq!(got, want);
            Ok(())
        })?;
    }
}

/// Excludes with no include rule: the app keeps every row no exclude
/// matches (target.md T1); disabling the only include is the same as
/// having none.
#[tokio::test]
async fn disabled_includes_count_as_an_empty_scope() {
    let store = mem().await;
    let stored = store
        .insert(vec![
            entry_of(1, true, "a.example", 443, "/"),
            entry_of(2, true, "x.test", 443, "/"),
        ])
        .await
        .unwrap();
    assert_eq!(stored.len(), 2);
    let shared = SharedScope::new(
        Scope::new()
            .include(ScopeRule::host("a.example").unwrap().enabled(false))
            .exclude(ScopeRule::host("x.test").unwrap()),
    );
    store.set_scope(shared.clone(), true);
    let q = HistoryQuery {
        in_scope_only: true,
        ..HistoryQuery::default()
    };
    assert_eq!(ids(&store, q.clone()).await, vec![1], "x.test is excluded");
    shared.update(|s| s.exclude[0].enabled = false);
    assert_eq!(ids(&store, q.clone()).await.len(), 2, "no rule enabled");
    shared.update(|s| s.include[0].enabled = true);
    assert_eq!(ids(&store, q).await, vec![1]);
}

/// `in_scope_only` over 100k rows: the function runs once per row the
/// other filters leave (a full scan for the first page of a sparse scope).
/// `cargo test -p hexe-core in_scope_latency -- --ignored --nocapture`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "benchmark: the 100k-row ingest takes a while in debug builds"]
async fn in_scope_latency_100k() {
    const N: u64 = 100_000;
    let dir = tempfile::tempdir().unwrap();
    let store = HistoryStore::open(&dir.path().join("bench.db"), StoreOptions::default())
        .await
        .unwrap();
    let all: Vec<u64> = (1..=N).collect();
    for chunk in all.chunks(2000) {
        let rows = chunk
            .iter()
            .map(|&i| {
                entry_of(
                    i,
                    true,
                    &format!("h{}.example", i % 200),
                    443,
                    &format!("/item/{i}/x?q={i}"),
                )
            })
            .collect();
        store.insert(rows).await.unwrap();
    }
    let shared = SharedScope::new(
        Scope::new()
            .include(ScopeRule::host("h7.example").unwrap())
            .include(ScopeRule::host("re:h1[0-9]\\.example").unwrap())
            .exclude(ScopeRule::default().with_path("/item/1").unwrap()),
    );
    store.set_scope(shared, true);
    let q = HistoryQuery {
        in_scope_only: true,
        limit: 200,
        sort: (SortColumn::Id, SortDir::Desc),
        ..HistoryQuery::default()
    };
    for label in ["first page", "again (warm)"] {
        let t = Instant::now();
        let rows = store.query(q.clone()).await.unwrap();
        eprintln!(
            "in scope, {label:<14} {:>10.2?} ({} rows)",
            t.elapsed(),
            rows.len()
        );
        assert_eq!(rows.len(), 200);
    }
    let t = Instant::now();
    let n = store.count(q.clone()).await.unwrap();
    eprintln!("in scope, count          {:>10.2?} ({n})", t.elapsed());
    assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
    let t = Instant::now();
    let tally = store.tally_matching(q, None).await.unwrap();
    eprintln!(
        "in scope, tally          {:>10.2?} ({}/{})",
        t.elapsed(),
        tally.matched,
        tally.total
    );
}
