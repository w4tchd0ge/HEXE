//! Phase 4 end-to-end run: every SC1 check at every discovered point of
//! the demo shop's twenty-request session (`hexe_core::demo`, loopback
//! only), through the same scope-attached `ScanRunner` the app uses.
//!
//! The shop has four planted flaws (plan §1): the export stack trace, the
//! negative cart `qty`, the unescaped `q` on `/search`, the IDOR on
//! `/api/v1/users/{id}`. Of these only the `/search?q=` reflection is an
//! in-band SC1 finding: the export trace is the same 500 for every input
//! (a passive finding, SC2), the negative quantity is a business-logic
//! value check (SC5, not claimed) and the IDOR needs an object-reference
//! neighbour (SC5, not claimed). So the expected SC1 result is exactly the
//! two reflection checks at `GET /search` `q`, plus the `ACCEPTED` leads,
//! and nothing else.
//!
//! `oob-interaction` runs with an attached Oracle that never calls back
//! (the shop fetches nothing): it must end `Inconclusive`, never an issue;
//! its wait is cut to 1 s.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

use hexe_core::demo::{play_session, DemoShop, ShopConfig};
use hexe_core::history::{HistoryStore, StoreOptions};
use hexe_core::insertion::{discover_with, DiscoverOptions};
use hexe_core::net::{Client, ClientConfig};
use hexe_core::oast::{MemoryBackend, OastBackend as _, OastClient};
use hexe_core::scanner::{CheckRegistry, ClientProbe, InsertionTarget, ScanRunner, Verdict};
use hexe_core::scope::{Scope, ScopeRule, SharedScope};
use hexe_core::send::{SendEngine, SendParams};

use crate::catalogue::SC1_CHECKS;
use crate::fixture::load_check;
use crate::server::OastSide;

/// Leads the plan accepts besides the flaws: `session-not-enforced` at the
/// real session cookie `sid` where the shop does not check it — `/search`
/// is a public page (Q5: a tentative lead with verify text until SC5), and
/// `/api/v1/*` never looks at the session at all (true: the API is
/// unauthenticated, the same root as the planted IDOR).
const ACCEPTED: &[(&str, &str, &str)] = &[
    ("session-not-enforced", "GET /search", "sid"),
    ("session-not-enforced", "GET /api/v1/users/42", "sid"),
    ("session-not-enforced", "PUT /api/v1/users/42", "sid"),
    ("session-not-enforced", "DELETE /api/v1/users/42", "sid"),
    ("session-not-enforced", "GET /api/v1/orders", "sid"),
];

/// The SC1 findings the shop must produce: `(check, request line, point)`.
const EXPECTED: &[(&str, &str, &str)] = &[
    ("reflected-input", "GET /search", "q"),
    ("reflection-context", "GET /search", "q"),
];

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sc1_checks_against_the_demo_shop() {
    let shop = DemoShop::start(ShopConfig {
        preferred_port: 0,
        ..ShopConfig::default()
    })
    .expect("demo shop starts on loopback");
    let addr = shop.local_addr();
    assert!(addr.ip().is_loopback());
    let client = Client::new(ClientConfig {
        read_timeout: Duration::from_secs(10),
        ..ClientConfig::default()
    })
    .unwrap();
    let session = play_session(&client, addr).await.expect("session plays");

    let scope = SharedScope::new(
        Scope::new().include(
            ScopeRule::host("127.0.0.1")
                .and_then(|r| r.with_ports(&addr.port().to_string()))
                .unwrap(),
        ),
    );
    let registry = CheckRegistry::builtin().unwrap();
    let history = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap();

    // Distinct request lines (the session repeats some).
    let mut seen = BTreeSet::new();
    let mut jobs = Vec::new();
    for ex in &session {
        let req = ex.request.clone();
        let line = String::from_utf8_lossy(req.as_bytes())
            .lines()
            .next()
            .unwrap_or("")
            .to_owned();
        if !seen.insert(line.clone()) {
            continue;
        }
        let points = discover_with(
            &req,
            DiscoverOptions {
                headers: true,
                host: true,
                structural: false,
            },
        )
        .points;
        for point in points {
            for check in registry.checks_for_point(&point) {
                if !SC1_CHECKS.contains(&check.id()) {
                    continue;
                }
                jobs.push((
                    line.clone(),
                    req.clone(),
                    point.clone(),
                    check.id().to_owned(),
                ));
            }
        }
    }
    assert!(!jobs.is_empty(), "no SC1 check was offered anywhere");

    let sem = Arc::new(Semaphore::new(4));
    let mut handles = Vec::new();
    for (line, req, point, id) in jobs {
        let (sem, scope, history, client) =
            (sem.clone(), scope.clone(), history.clone(), client.clone());
        let target = shop.target();
        handles.push(tokio::spawn(async move {
            let _p = sem.acquire_owned().await;
            let check = if id == "oob-interaction" {
                load_check(&id, &[("oast_wait_secs = 10", "oast_wait_secs = 1")]).unwrap()
            } else {
                load_check(&id, &[]).unwrap()
            };
            let mut runner = ScanRunner::new(SendEngine::new(client))
                .with_scope(scope)
                .with_history(history)
                .with_params(SendParams {
                    timeout: Some(Duration::from_secs(10)),
                    max_response_body: None,
                });
            if id == "oob-interaction" {
                let backend = MemoryBackend::new(Some(OastSide::location()));
                let c: Arc<dyn OastClient> = Arc::from(backend.create_client().await.unwrap());
                runner = runner.with_oast(Arc::new(ClientProbe::new(c)));
            }
            let short = line
                .split('?')
                .next()
                .unwrap_or(&line)
                .replace(" HTTP/1.1", "");
            let name = point.name.clone();
            let taxonomy = point.context.taxonomy();
            let it = InsertionTarget::at_point(target, req, point);
            let r = tokio::time::timeout(
                Duration::from_secs(60),
                runner.run(&check, &it, "demo", &CancellationToken::new()),
            )
            .await;
            (id, short, name, taxonomy, r)
        }));
    }

    let mut found = Vec::new();
    let mut problems = Vec::new();
    let mut runs = 0usize;
    for h in handles {
        let (id, line, name, taxonomy, r) = h.await.unwrap();
        runs += 1;
        match r {
            Err(_) => problems.push(format!("{id} at {line} {taxonomy}:{name}: hung")),
            Ok(Err(e)) => problems.push(format!("{id} at {line} {taxonomy}:{name}: error {e}")),
            Ok(Ok(rep)) => {
                if id == "oob-interaction" && !matches!(rep.verdict, Verdict::Inconclusive { .. }) {
                    problems.push(format!(
                        "oob-interaction at {line} {taxonomy}:{name}: {} (no callback must be inconclusive)",
                        crate::assert::describe(&rep.verdict)
                    ));
                }
                for i in rep.issues() {
                    found.push((
                        id.clone(),
                        line.clone(),
                        name.clone(),
                        format!(
                            "{id} at {line} {taxonomy}:{name} ({:?}, {:.2}, payload {:?})",
                            i.severity,
                            i.confidence,
                            String::from_utf8_lossy(&i.payload.raw)
                        ),
                    ));
                }
            }
        }
    }
    shop.stop().await;

    eprintln!("demo shop: {runs} check runs");
    for f in &found {
        eprintln!("  issue: {}", f.3);
    }
    let missing: Vec<_> = EXPECTED
        .iter()
        .filter(|(c, l, p)| !found.iter().any(|f| f.0 == *c && f.1 == *l && f.2 == *p))
        .collect();
    let unexpected: Vec<&str> = found
        .iter()
        .filter(|f| {
            !EXPECTED
                .iter()
                .chain(ACCEPTED)
                .any(|(c, l, p)| f.0 == *c && f.1 == *l && f.2 == *p)
        })
        .map(|f| f.3.as_str())
        .collect();
    assert!(
        missing.is_empty() && unexpected.is_empty() && problems.is_empty(),
        "demo shop: missing (FN) {missing:?}; unexpected (FP) {unexpected:#?}; problems {problems:#?}"
    );
}

/// SC2 Phase 4: the passive built-ins over the demo shop's recorded
/// session (no request is sent by the run). Expected: `version-banner` on
/// `Server: shopd/2.4` and `error-text-in-traffic` on the export stack
/// trace. Every booked entry is printed for the FP review; zero egress is
/// asserted by storing a second copy aimed at a counting listener.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sc2_demo_shop_recorded_session() {
    use hexe_core::history::{NewEntry, ToolSource};
    use hexe_core::scanner::PassiveRunner;

    let shop = DemoShop::start(ShopConfig {
        preferred_port: 0,
        ..ShopConfig::default()
    })
    .expect("demo shop starts on loopback");
    let addr = shop.local_addr();
    let client = Client::new(ClientConfig {
        read_timeout: Duration::from_secs(10),
        ..ClientConfig::default()
    })
    .unwrap();
    let session = play_session(&client, addr).await.expect("session plays");
    let shop_target = shop.target();
    shop.stop().await;

    let (listener, connections) = crate::passive::counting_listener().await;
    let scope = SharedScope::new(Scope::new().include(ScopeRule::host("127.0.0.1").unwrap()));
    let runner = PassiveRunner::builtin().unwrap().with_scope(scope);
    let history = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap();
    history.set_insert_observer(runner.observer());
    let mut rows = Vec::new();
    for ex in &session {
        for t in [shop_target.clone(), listener.clone()] {
            rows.push(NewEntry::new(
                ToolSource::Proxy,
                t,
                ex.request.clone(),
                Some(ex.response.clone()),
            ));
        }
    }
    history.insert(rows).await.unwrap();
    runner.drain().await;
    let book = runner.issue_book();
    let mut lines: Vec<String> = Vec::new();
    for e in book.entries() {
        let mut what = String::new();
        if let Some(s) = e.issue.hit.spans.first() {
            if let Ok(Some(rec)) = history.get(hexe_core::history::HistoryId(s.txn.0)).await {
                let bytes = match s.which {
                    hexe_core::findings::Side::Request => rec.request.as_bytes().to_vec(),
                    hexe_core::findings::Side::Response => rec
                        .response
                        .map(|r| r.as_bytes().to_vec())
                        .unwrap_or_default(),
                };
                let (a, b) = (s.byte_range.start as usize, s.byte_range.end as usize);
                what = String::from_utf8_lossy(bytes.get(a..b.min(bytes.len())).unwrap_or(&[]))
                    .chars()
                    .take(70)
                    .collect();
            }
        }
        lines.push(format!(
            "{} :{} {} ×{} {:?} {:.2} [{}] {what:?}",
            e.key.check_id,
            e.key.port,
            e.key.path_template,
            e.occurrences,
            e.issue.severity,
            e.issue.confidence,
            e.key.variant.clone().unwrap_or_default()
        ));
    }
    lines.sort();
    eprintln!("demo shop passive: {} entries", lines.len());
    for l in &lines {
        eprintln!("  {l}");
    }
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(
        connections.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "egress"
    );
    let has = |c: &str, needle: &str| {
        lines
            .iter()
            .any(|l| l.starts_with(&format!("{c} ")) && l.contains(needle))
    };
    assert!(
        has("version-banner", "shopd/2.4"),
        "FN: version-banner on shopd/2.4"
    );
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("error-text-in-traffic ") && l.contains("export")),
        "FN: error-text-in-traffic on the export stack trace"
    );
}
