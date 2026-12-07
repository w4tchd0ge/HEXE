//! SC2 review round (plan §19), core side, tests written first by QA: V5
//! CORS same-site (same host or a subdomain of the request host; no
//! last-two-labels guess), the single-exchange CORS claim, passive checks
//! reading proxy rows only, and the book cap evicting passive entries
//! before active ones.

use std::sync::Arc;

use hexe_core::findings::Severity;
use hexe_core::history::{HistoryId, HistoryStore, NewEntry, StoreOptions, ToolSource};
use hexe_core::http::HttpMessage;
use hexe_core::insertion::Context;
use hexe_core::matcher::{HitRecord, MatcherId, PayloadView};
use hexe_core::net::{Scheme, Target};
use hexe_core::scanner::{
    CheckInfo, Issue, IssueBook, IssueKey, PassiveExchange, PassiveRunner, MAX_BOOK_ENTRIES,
};
use hexe_core::scope::{Scope, ScopeRule, SharedScope};

use crate::fixture::get;

// --- V5: CORS same-site ------------------------------------------------------

/// The passive issues of one credentialed CORS exchange on `host` that
/// reflects `origin`.
fn cors(host: &str, origin: &str) -> Vec<Issue> {
    let runner = PassiveRunner::builtin()
        .expect("built-ins")
        .with_scope(SharedScope::new(
            Scope::new().include(ScopeRule::host(host).expect("rule")),
        ));
    let target = Target::new(Scheme::Https, host, 443);
    let source = ToolSource::Proxy;
    let request = format!("GET /api/me HTTP/1.1\r\nHost: {host}\r\nOrigin: {origin}\r\n\r\n");
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nAccess-Control-Allow-Origin: {origin}\r\n\
         Access-Control-Allow-Credentials: true\r\nVary: Origin\r\nContent-Length: 2\r\n\r\n{{}}"
    );
    runner
        .inspect(&PassiveExchange {
            id: HistoryId(1),
            source: &source,
            target: &target,
            request: request.as_bytes(),
            response: Some(response.as_bytes()),
        })
        .into_iter()
        .filter(|i| i.check_id == "cors-reflected-origin")
        .collect()
}

#[test]
fn cors_another_site_under_a_public_suffix_is_reported() {
    // `co.uk` is a public suffix: shop.co.uk and evil.co.uk are two sites.
    assert!(
        !cors("shop.co.uk", "https://evil.co.uk").is_empty(),
        "same-site: evil.co.uk read as the same site as shop.co.uk (last-two-labels guess)"
    );
}

#[test]
fn cors_another_tenant_on_a_shared_host_suffix_is_reported() {
    assert!(
        !cors("victim.github.io", "https://attacker.github.io").is_empty(),
        "same-site: attacker.github.io read as the same site as victim.github.io"
    );
}

#[test]
fn cors_a_parent_domain_origin_is_reported() {
    // §19 V5: same-site is the same host or a subdomain of the request
    // host; anything else with credentials is a lead.
    assert!(
        !cors("app.shop.test", "https://shop.test").is_empty(),
        "same-site: the parent domain of the request host was treated as same-site"
    );
}

#[test]
fn cors_a_subdomain_of_the_request_host_or_the_host_itself_is_quiet() {
    for origin in [
        "https://app.shop.test",
        "https://a.b.shop.test",
        "https://shop.test",
        "https://shop.test:8443",
        // RFC 3986 §3.2.2: host names are case-insensitive.
        "https://SHOP.test",
        "https://App.Shop.Test",
    ] {
        assert!(
            cors("shop.test", origin).is_empty(),
            "same-site: {origin} on shop.test was reported"
        );
    }
    // A look-alike is not a subdomain.
    assert!(
        !cors("shop.test", "https://evilshop.test").is_empty(),
        "same-site: evilshop.test read as a subdomain of shop.test"
    );
}

#[test]
fn cors_one_exchange_claims_only_what_it_shows() {
    let issues = cors("shop.test", "https://other-site.test");
    let issue = issues
        .first()
        .unwrap_or_else(|| panic!("HARNESS ERROR: no CORS issue"));
    assert!(
        issue.confidence <= 0.6,
        "claim: one reflected origin graded {} (≤ 0.6 until two different origins are seen)",
        issue.confidence
    );
    let text = format!(
        "{} {}",
        issue.name,
        issue.info.description.as_deref().unwrap_or_default()
    )
    .to_ascii_lowercase();
    assert!(
        !text.contains("any origin"),
        "claim: one exchange is worded as \"reflects any origin\": {text:?}"
    );
}

// --- passive checks read proxy rows only -------------------------------------

const BANNER: &str = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nServer: Apache/2.4.57 (Unix)\r\nContent-Length: 4\r\n\r\nok!!";

/// §19 nit (spec §187): only proxied rows are judged; a Recast cast or an
/// Apprentice send is the user's (or the agent's) own probe.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn passive_checks_read_proxy_rows_only() {
    let runner = PassiveRunner::builtin()
        .expect("built-ins")
        .with_scope(crate::passive::scope());
    let store = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .expect("store");
    store.set_insert_observer(runner.observer());
    let row = |source: ToolSource, path: &str| {
        NewEntry::new(
            source,
            Target::new(Scheme::Https, "shop.test", 443),
            HttpMessage::request(get(path, &[]).into_bytes()),
            Some(HttpMessage::response(BANNER.as_bytes().to_vec())),
        )
    };
    store
        .insert(vec![
            row(ToolSource::Recast, "/r/"),
            row(ToolSource::Apprentice, "/a/"),
        ])
        .await
        .expect("insert");
    runner.drain().await;
    runner.sweep(&store).await.expect("sweep");
    let booked: Vec<String> = runner
        .issue_book()
        .entries()
        .iter()
        .map(|e| format!("{} ×{}", e.key.check_id, e.occurrences))
        .collect();
    assert!(
        booked.is_empty(),
        "source: Recast/Apprentice rows were judged by passive checks: {booked:?}"
    );
    // Sanity: a proxied row is.
    store
        .insert(vec![row(ToolSource::Proxy, "/p/")])
        .await
        .expect("insert");
    runner.drain().await;
    assert!(
        runner
            .issue_book()
            .entries()
            .iter()
            .any(|e| e.key.check_id == "version-banner"),
        "HARNESS ERROR: a proxied banner row booked nothing"
    );
}

// --- book cap: passive evicted before active ---------------------------------

fn dummy(check: &str) -> Issue {
    Issue {
        check_id: check.into(),
        name: check.into(),
        severity: Severity::Medium,
        tags: Vec::new(),
        confidence: 0.9,
        insertion: Context::PathSegment,
        payload: PayloadView::transformed(Vec::new(), Vec::new()),
        hit: HitRecord::empty(MatcherId::new("signature"), 0.9),
        origin_ref: format!("scan/{check}"),
        info: Arc::new(CheckInfo::default()),
        oast: Vec::new(),
    }
}

/// §19 nit: at the book cap the oldest **passive** entry goes first; an
/// active scan's issue (the user ran it on purpose) is never pushed out by
/// passive traffic.
#[test]
fn a_full_book_evicts_the_oldest_passive_entry_before_an_active_one() {
    let active = IssueKey {
        check_id: "reflected-input".into(),
        scheme: Scheme::Https,
        host: "shop.test".into(),
        port: 443,
        method: "GET".into(),
        path_template: "/search".into(),
        point: "param.value:q".into(),
        variant: None,
    };
    let passive = |i: usize| {
        IssueKey::passive(
            "version-banner",
            &Target::new(Scheme::Https, format!("h{i}.shop.test"), 443),
            None,
            None,
        )
    };
    let mut book = IssueBook::new();
    book.record_keyed(active.clone(), &dummy("reflected-input"));
    for i in 0..MAX_BOOK_ENTRIES {
        book.record_keyed(passive(i), &dummy("version-banner"));
    }
    assert_eq!(book.len(), MAX_BOOK_ENTRIES, "HARNESS ERROR: cap");
    assert!(
        book.get(&active).is_some(),
        "cap: passive traffic evicted the active scan's issue"
    );
    assert!(
        book.get(&passive(0)).is_none(),
        "cap: the oldest passive entry was kept while the book overflowed"
    );
    assert!(book.get(&passive(MAX_BOOK_ENTRIES - 1)).is_some());
}
