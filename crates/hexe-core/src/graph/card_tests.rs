//! Tests for the node card (U9, `map.md` §7, G9–G12): sections per kind,
//! bounded counts (`N+`), hostile text cut, disabled Next rows with their
//! reasons, the intrusive class, and the request-row change notes.

use std::time::{Duration, Instant};

use crate::assets::{AssetOptions, AssetStore};
use crate::findings::{
    Asset, FindingDraft, FindingsStore, Origin, OriginKind, Severity,
    StoreOptions as FindingsOptions,
};
use crate::history::{HistoryId, HistoryStore, NewEntry, StoreOptions, ToolSource};
use crate::http::HttpMessage;
use crate::net::{Scheme, Target};
use crate::scope::{Scope, ScopeRule, SharedScope};

use super::derive::Graph;
use super::*;

async fn history() -> HistoryStore {
    HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap()
}

fn post(host: &str, path: &str, body: &str, cookie: &str) -> NewEntry {
    let req = format!(
        "POST {path} HTTP/1.1\r\nHost: {host}\r\nCookie: {cookie}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let resp = "HTTP/1.1 201 Created\r\nContent-Length: 2\r\n\r\nok";
    NewEntry::new(
        ToolSource::Proxy,
        Target::new(Scheme::Https, host, 443),
        HttpMessage::request(req.into_bytes()),
        Some(HttpMessage::response(resp.as_bytes().to_vec())),
    )
}

const GNMAP: &[u8] = b"# Nmap 7.94 scan initiated as: nmap -sV -oA s 192.0.2.10\n\
Host: 192.0.2.10 (shop.example)\tStatus: Up\n\
Host: 192.0.2.10 (shop.example)\tPorts: 445/open/tcp//microsoft-ds///, 443/open/tcp//ssl|http//nginx 1.24.0/\tIgnored State: closed (0)\n\
# Nmap done at -- 1 IP address (1 host up) scanned in 1.00 seconds\n";

async fn assets() -> AssetStore {
    let store = AssetStore::open_in_memory(AssetOptions::default())
        .await
        .unwrap();
    store.import_bytes("s.gnmap", GNMAP.to_vec()).await.unwrap();
    store
}

async fn findings() -> FindingsStore {
    FindingsStore::open_in_memory(FindingsOptions::default())
        .await
        .unwrap()
}

fn orchestration() -> Orchestration {
    use crate::actions::Availability;
    let mut t = std::collections::BTreeMap::new();
    t.insert(
        "nxc".to_owned(),
        Availability::Present {
            path: "/usr/bin/nxc".into(),
            version: None,
        },
    );
    t.insert(
        "ffuf".to_owned(),
        Availability::Missing {
            hint: "go install ffuf".into(),
        },
    );
    let registry = std::sync::Arc::new(crate::actions::ActionRegistry::builtin().unwrap());
    Orchestration::new(registry, t)
}

fn next(card: &Card) -> Vec<&Pivot> {
    card.section(&SectionKind::Next)
        .map(|s| {
            s.rows
                .iter()
                .filter_map(|r| match r {
                    CardRow::Next(p) => Some(p),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_host_card_has_facts_services_next_and_imports() {
    let store = history().await;
    let assets = assets().await;
    let scope = SharedScope::new(Scope::new().include(ScopeRule::host("192.0.2.10").unwrap()));
    let g = Graph::new(&store)
        .with_assets(&assets)
        .with_scope(scope)
        .with_orchestration(orchestration());
    let card = g
        .card(&CardKey::of(NodeId::Host("192.0.2.10".into())))
        .await
        .unwrap();
    let kinds: Vec<SectionKind> = card.sections.iter().map(|s| s.kind).collect();
    assert_eq!(
        kinds,
        vec![
            SectionKind::Facts,
            SectionKind::Services,
            SectionKind::Next,
            SectionKind::Imports
        ],
        "empty sections (findings, credentials) are not included"
    );
    let facts = card.section(&SectionKind::Facts).unwrap();
    let scope_fact = facts.rows.iter().find_map(|r| match r {
        CardRow::Fact {
            kind: FactKind::Scope,
            value: FactValue::Text(t),
            ..
        } => Some(t.clone()),
        _ => None,
    });
    assert_eq!(
        scope_fact.as_deref(),
        Some("rule 192.0.2.10"),
        "the reason, not the state"
    );
    assert_eq!(
        card.section(&SectionKind::Services).unwrap().total,
        Some(Count::Exact(2))
    );
    // G9: ffuf (missing) is offered disabled with its reason; nxc is live.
    let rows = next(&card);
    let ffuf = rows
        .iter()
        .find(|p| matches!(&p.action, PivotAction::Orchestrate(t) if t.tool == "ffuf"))
        .expect("the missing tool is listed");
    assert_eq!(ffuf.disabled.as_deref(), Some("needs ffuf · not installed"));
    assert!(rows.iter().any(
        |p| p.enabled() && matches!(&p.action, PivotAction::Orchestrate(t) if t.tool == "nxc")
    ));
    // QA-2979: a tool not checked yet reads as being checked (the card is
    // asked again when the check ends), never as a dead end.
    let unchecked: Vec<_> = rows
        .iter()
        .filter_map(|p| match &p.action {
            PivotAction::Orchestrate(t) if t.tool != "nxc" && t.tool != "ffuf" => {
                Some((t.tool.clone(), p.disabled.clone()))
            }
            _ => None,
        })
        .collect();
    assert!(!unchecked.is_empty(), "the builtins name other tools");
    for (tool, why) in unchecked {
        assert_eq!(why, Some(format!("needs {tool} · {TOOL_CHECKING}")));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_excluded_host_gets_every_tool_disabled() {
    let store = history().await;
    let assets = assets().await;
    let scope = SharedScope::new(
        Scope::new()
            .include(ScopeRule::host("*.example").unwrap())
            .exclude(ScopeRule::host("192.0.2.10").unwrap()),
    );
    let g = Graph::new(&store)
        .with_assets(&assets)
        .with_scope(scope)
        .with_orchestration(orchestration());
    let card = g
        .card(&CardKey::of(NodeId::Service {
            host: "192.0.2.10".into(),
            port: 445,
        }))
        .await
        .unwrap();
    let rows = next(&card);
    assert!(!rows.is_empty());
    for p in rows
        .iter()
        .filter(|p| matches!(p.action, PivotAction::Orchestrate(_)))
    {
        assert_eq!(p.disabled.as_deref(), Some("excluded · tools never run"));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_out_of_scope_host_keeps_its_tools_for_the_ordinary_confirm() {
    let store = history().await;
    let assets = assets().await;
    let scope = SharedScope::new(Scope::new().include(ScopeRule::host("other.test").unwrap()));
    let g = Graph::new(&store)
        .with_assets(&assets)
        .with_scope(scope)
        .with_orchestration(orchestration());
    let card = g
        .card(&CardKey::of(NodeId::Service {
            host: "192.0.2.10".into(),
            port: 445,
        }))
        .await
        .unwrap();
    // Out of scope (not excluded): runnable; the run asks the scope
    // question first (the ordinary path).
    assert!(next(&card)
        .iter()
        .any(|p| p.enabled() && matches!(p.action, PivotAction::Orchestrate(_))));
    // Credentials are host-level and none exist: no section.
    assert!(card.section(&SectionKind::Credentials).is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_endpoint_card_lists_requests_params_cookies_and_notes() {
    let store = history().await;
    let a = store
        .insert(vec![post(
            "shop.example",
            "/api/v1/cart",
            r#"{"qty":3}"#,
            "sid=c0ffee",
        )])
        .await
        .unwrap()[0]
        .id;
    let mut child = post(
        "shop.example",
        "/api/v1/cart",
        r#"{"qty":-3}"#,
        "sid=c0ffee",
    );
    child.source = ToolSource::Recast;
    child.parent_id = Some(a);
    let b = store.insert(vec![child]).await.unwrap()[0].id;
    // Another path is not this endpoint's.
    store
        .insert(vec![post("shop.example", "/api/v1/cartx", "{}", "x=1")])
        .await
        .unwrap();
    let g = Graph::new(&store);
    let card = g
        .card(&CardKey::of(NodeId::Endpoint {
            origin: "https://shop.example".into(),
            path: "/api/v1/cart".into(),
        }))
        .await
        .unwrap();
    let reqs = card.section(&SectionKind::Requests).unwrap();
    assert_eq!(reqs.total, Some(Count::Exact(2)));
    let ids: Vec<HistoryId> = reqs
        .rows
        .iter()
        .filter_map(|r| match r {
            CardRow::Request { id, .. } => Some(*id),
            _ => None,
        })
        .collect();
    assert_eq!(ids, vec![a, b], "newest last");
    // G12: the Recast attempt says what changed against its parent.
    let note = reqs.rows.iter().find_map(|r| match r {
        CardRow::Request { id, note, .. } if *id == b => Some(note.clone()),
        _ => None,
    });
    assert_eq!(
        note,
        Some(vec![Change {
            name: "qty".into(),
            value: CardValue::plain("-3")
        }])
    );
    let params = card.section(&SectionKind::Params).unwrap();
    match &params.rows[0] {
        CardRow::Param {
            taxonomy,
            name,
            values,
            ..
        } => {
            assert_eq!(name, "qty");
            assert!(taxonomy.starts_with("body.json"), "{taxonomy}");
            let shown: Vec<&str> = values.iter().map(|v| v.text.as_str()).collect();
            assert_eq!(shown, vec!["-3", "3"]);
            assert!(values.iter().all(|v| !v.secret), "a plain param shows");
        }
        other => panic!("{other:?}"),
    }
    let cookies = card.section(&SectionKind::Cookies).unwrap();
    assert!(matches!(
        &cookies.rows[0],
        CardRow::Cookie { name, requests, value } if name == "sid"
            && *requests == Count::Exact(2)
            && value.secret
            && value.chars == 6
    ));
    // Next: Scan, Send, then in Traffic; nothing disabled here.
    let rows = next(&card);
    assert!(matches!(rows[0].action, PivotAction::RevealInsertion(id) if id == b));
    assert!(matches!(
        rows.last().unwrap().action,
        PivotAction::FilterHistory(_)
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn endpoint_findings_are_the_ones_on_its_path() {
    let store = history().await;
    let cart = store
        .insert(vec![post("shop.example", "/api/v1/cart", "{}", "a=1")])
        .await
        .unwrap()[0]
        .id;
    let other = store
        .insert(vec![post("shop.example", "/login", "{}", "a=1")])
        .await
        .unwrap()[0]
        .id;
    let f = findings().await;
    for (title, id, sev) in [
        ("negative qty", cart, Severity::High),
        ("login", other, Severity::Low),
    ] {
        let mut d = FindingDraft::titled(title);
        d.severity = sev;
        d.origin = Some(Origin {
            kind: OriginKind::History,
            reference: format!("#{}", id.0),
        });
        d.assets = vec![Asset::host("shop.example")];
        f.create(d, Vec::new()).await.unwrap();
    }
    let g = Graph::new(&store).with_findings(&f);
    let card = g
        .card(&CardKey::of(NodeId::Endpoint {
            origin: "https://shop.example".into(),
            path: "/api/v1/cart".into(),
        }))
        .await
        .unwrap();
    let s = card.section(&SectionKind::Findings).unwrap();
    assert_eq!(s.total, Some(Count::Exact(1)));
    assert!(matches!(
        &s.rows[0],
        CardRow::Finding { title, evidence, severity, .. }
            if title == "negative qty" && *evidence == Some(cart) && *severity == Severity::High
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hostile_values_are_cut_and_never_panic() {
    let store = history().await;
    let long = format!("\u{202e}\x1b[31m{}", "A".repeat(10_000));
    let body = format!(r#"{{"note":"{long}"}}"#);
    store
        .insert(vec![post("h.test", "/p", &body, &format!("c={long}"))])
        .await
        .unwrap();
    let g = Graph::new(&store);
    let card = g
        .card(&CardKey::of(NodeId::Endpoint {
            origin: "https://h.test".into(),
            path: "/p".into(),
        }))
        .await
        .unwrap();
    for s in &card.sections {
        for r in &s.rows {
            match r {
                CardRow::Param { values, name, .. } => {
                    assert!(values.iter().all(|v| v.text.chars().count() <= VALUE_CHARS));
                    // Its length is kept for the mask; 64+ chars is secret.
                    assert!(values.iter().all(|v| v.secret && v.chars > 10_000));
                    assert!(name.chars().count() <= 64);
                }
                CardRow::Cookie { value, .. } => {
                    assert!(value.text.chars().count() <= VALUE_CHARS && value.secret)
                }
                CardRow::Request { url, .. } => assert!(url.chars().count() <= MAX_TEXT),
                _ => {}
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hundred_thousand_requests_count_capped_and_fast() {
    let store = history().await;
    let total = 100_000;
    let mut batch = Vec::with_capacity(5_000);
    for i in 0..total {
        batch.push(post("big.test", &format!("/api?i={i}"), "{}", "s=1"));
        if batch.len() == 5_000 {
            store.insert(std::mem::take(&mut batch)).await.unwrap();
        }
    }
    let g = Graph::new(&store);
    let start = Instant::now();
    let card = g
        .card(&CardKey::of(NodeId::Endpoint {
            origin: "https://big.test".into(),
            path: "/api".into(),
        }))
        .await
        .unwrap();
    let took = start.elapsed();
    let reqs = card.section(&SectionKind::Requests).unwrap();
    assert!(reqs.total.unwrap().is_capped(), "{:?}", reqs.total);
    assert_eq!(reqs.total.unwrap().label(), "500+");
    assert_eq!(reqs.rows.len(), Caps::default().neighbor_sample);
    // Off the UI thread, but still bounded: never a full-table walk.
    assert!(took < Duration::from_secs(20), "card took {took:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn five_thousand_findings_on_a_host_count_capped() {
    let store = history().await;
    let f = findings().await;
    for i in 0..5_000 {
        let mut d = FindingDraft::titled(format!("f{i}"));
        d.assets = vec![Asset::host("many.test")];
        f.create(d, Vec::new()).await.unwrap();
    }
    let g = Graph::new(&store).with_findings(&f);
    let card = g
        .card(&CardKey::of(NodeId::Host("many.test".into())))
        .await
        .unwrap();
    let s = card.section(&SectionKind::Findings).unwrap();
    assert_eq!(s.total.unwrap().label(), "500+");
    assert_eq!(s.rows.len(), Caps::default().neighbor_sample);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn credentials_show_on_their_host_without_a_secret() {
    let store = history().await;
    let g = Graph::new(&store).with_creds(vec![CredRef {
        key: "c1".into(),
        label: "alice".into(),
        hosts: vec!["192.0.2.10".into()],
        detail: "password · CORP\\alice".into(),
    }]);
    let card = g
        .card(&CardKey::of(NodeId::Service {
            host: "192.0.2.10".into(),
            port: 445,
        }))
        .await
        .unwrap();
    let s = card.section(&SectionKind::Credentials).unwrap();
    assert!(matches!(
        &s.rows[0],
        CardRow::Node { node: NodeId::Cred(k), note: Some(n), .. } if k == "c1" && n == "on host"
    ));
}

/// QA-2254: more credentials than the sample, more param or cookie names
/// than the cap: the counts say so (`+N more`, `24+`), never a fake exact
/// number equal to what is shown.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn capped_sections_never_claim_an_exact_count() {
    let store = history().await;
    let names = (0..40).map(|i| format!("p{i}=1")).collect::<Vec<_>>();
    let body = names.join("&");
    let cookies = (0..40)
        .map(|i| format!("c{i}=v"))
        .collect::<Vec<_>>()
        .join("; ");
    let req = format!(
        "POST /form HTTP/1.1\r\nHost: wide.test\r\nCookie: {cookies}\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    store
        .insert(vec![NewEntry::new(
            ToolSource::Proxy,
            Target::new(Scheme::Https, "wide.test", 443),
            HttpMessage::request(req.into_bytes()),
            None,
        )])
        .await
        .unwrap();
    let creds = (0..30)
        .map(|i| CredRef {
            key: format!("c{i}"),
            label: format!("user{i}"),
            hosts: vec!["wide.test".into()],
            detail: "password".into(),
        })
        .collect();
    let g = Graph::new(&store).with_creds(creds);
    let card = g
        .card(&CardKey::of(NodeId::Endpoint {
            origin: "https://wide.test".into(),
            path: "/form".into(),
        }))
        .await
        .unwrap();
    let cap = Caps::default().param_cap;
    let p = card.section(&SectionKind::Params).unwrap();
    assert_eq!(p.rows.len(), cap);
    assert!(p.total.unwrap().is_capped(), "{:?}", p.total);
    let c = card.section(&SectionKind::Cookies).unwrap();
    assert_eq!(c.rows.len(), cap);
    assert!(c.total.unwrap().is_capped(), "{:?}", c.total);
    let card = g
        .card(&CardKey::of(NodeId::Host("wide.test".into())))
        .await
        .unwrap();
    let s = card.section(&SectionKind::Credentials).unwrap();
    assert_eq!(s.rows.len(), Caps::default().neighbor_sample);
    assert_eq!(s.total, Some(Count::Exact(30)));
    assert_eq!(s.hidden(), 30 - Caps::default().neighbor_sample);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_generic_card_lists_neighbour_groups() {
    let store = history().await;
    store
        .insert(vec![post("h.test", "/a?id=1", "{}", "s=1")])
        .await
        .unwrap();
    let g = Graph::new(&store);
    let card = g
        .card(&CardKey::of(NodeId::ParamName("id".into())))
        .await
        .unwrap();
    assert!(card
        .section(&SectionKind::Related(EdgeKind::AppearedIn))
        .is_some());
    assert!(card.section(&SectionKind::Next).is_some());
}

/// QA-2253: values of secret-sounding names, secret-looking values and
/// every cookie are marked to mask; plain ones are not.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn secret_values_are_marked_to_mask() {
    let store = history().await;
    let body = r#"{"password":"hunter2","qty":3,"note":"eyJhbGciOiJIUzI1NiJ9.e30.x","sku":"A-1"}"#;
    store
        .insert(vec![post(
            "shop.example",
            "/api/v1/login?access_token=abc&page=2",
            body,
            "theme=dark",
        )])
        .await
        .unwrap();
    let g = Graph::new(&store);
    let card = g
        .card(&CardKey::of(NodeId::Endpoint {
            origin: "https://shop.example".into(),
            path: "/api/v1/login".into(),
        }))
        .await
        .unwrap();
    let params = card.section(&SectionKind::Params).unwrap();
    let secret = |want: &str| {
        params.rows.iter().find_map(|r| match r {
            CardRow::Param { name, values, .. } if name == want => {
                Some(values.iter().all(|v| v.secret))
            }
            _ => None,
        })
    };
    assert_eq!(secret("password"), Some(true));
    assert_eq!(secret("access_token"), Some(true));
    assert_eq!(secret("note"), Some(true), "a JWT-looking value");
    assert_eq!(secret("qty"), Some(false));
    assert_eq!(secret("sku"), Some(false));
    assert_eq!(secret("page"), Some(false));
    let cookies = card.section(&SectionKind::Cookies).unwrap();
    assert!(
        matches!(&cookies.rows[0], CardRow::Cookie { value, .. } if value.secret),
        "cookies are always masked"
    );
}

/// QA-2257: cookie counts come from the parsed `Cookie` headers of a
/// bounded sample, never a substring that happens to be in a query.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cookie_counts_read_cookie_headers_of_a_bounded_sample() {
    let store = history().await;
    // Two requests carry the cookie; one only names it in its query.
    store
        .insert(vec![
            post("shop.example", "/p", "{}", "sid=1"),
            post("shop.example", "/p", "{}", "sid=2"),
            post("shop.example", "/q?sid=3", "{}", "other=1"),
        ])
        .await
        .unwrap();
    let g = Graph::new(&store);
    let card = g
        .card(&CardKey::of(NodeId::Endpoint {
            origin: "https://shop.example".into(),
            path: "/p".into(),
        }))
        .await
        .unwrap();
    let cookies = card.section(&SectionKind::Cookies).unwrap();
    assert!(
        matches!(&cookies.rows[0], CardRow::Cookie { name, requests, .. }
            if name == "sid" && *requests == Count::Exact(2)),
        "{:?}",
        cookies.rows
    );
    // Past the sample the count is a lower bound.
    let many: Vec<NewEntry> = (0..COOKIE_SAMPLE + 5)
        .map(|_| post("big.example", "/p", "{}", "sid=1"))
        .collect();
    store.insert(many).await.unwrap();
    let card = g
        .card(&CardKey::of(NodeId::Endpoint {
            origin: "https://big.example".into(),
            path: "/p".into(),
        }))
        .await
        .unwrap();
    let cookies = card.section(&SectionKind::Cookies).unwrap();
    assert!(
        matches!(&cookies.rows[0], CardRow::Cookie { requests: Count::AtLeast(n), .. }
            if *n == COOKIE_SAMPLE),
        "{:?}",
        cookies.rows
    );
}

/// QA-2271: a cookie the card's own listed rows carry never reads `0+`.
/// The bounded host sample can miss an old listed row; the count takes the
/// shown rows (to this host) as its floor.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_listed_rows_cookie_never_reads_zero_plus() {
    let store = history().await;
    // One old request to /account carries `sid`; the host's newest
    // COOKIE_SAMPLE rows (all to /other) do not, so the sample count is 0.
    store
        .insert(vec![post("shop.example", "/account", "{}", "sid=1")])
        .await
        .unwrap();
    let many: Vec<NewEntry> = (0..COOKIE_SAMPLE + 5)
        .map(|_| post("shop.example", "/other", "{}", "theme=light"))
        .collect();
    store.insert(many).await.unwrap();
    let g = Graph::new(&store);
    let card = g
        .card(&CardKey::of(NodeId::Endpoint {
            origin: "https://shop.example".into(),
            path: "/account".into(),
        }))
        .await
        .unwrap();
    let cookies = card.section(&SectionKind::Cookies).unwrap();
    assert!(
        matches!(&cookies.rows[0], CardRow::Cookie { name, requests, .. }
            if name == "sid" && *requests == Count::AtLeast(1)),
        "{:?}",
        cookies.rows
    );
}

/// QA-2258: a param with more distinct values than counted says `N+`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn many_distinct_values_are_a_lower_bound() {
    let store = history().await;
    let rows: Vec<NewEntry> = (0..25)
        .map(|i| post("shop.example", &format!("/v?id={i}"), "{}", "a=1"))
        .collect();
    store.insert(rows).await.unwrap();
    let g = Graph::new(&store);
    let card = g
        .card(&CardKey::of(NodeId::Endpoint {
            origin: "https://shop.example".into(),
            path: "/v".into(),
        }))
        .await
        .unwrap();
    let params = card.section(&SectionKind::Params).unwrap();
    assert!(
        matches!(
            &params.rows[0],
            CardRow::Param {
                distinct: Count::Exact(25),
                ..
            }
        ),
        "{:?}",
        params.rows
    );
}

/// The fix round's §7.3: an out-of-scope host's runnable tool rows carry
/// the muted `asks first · not in scope` note; an in-scope host's do not.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn out_of_scope_tool_rows_say_they_ask_first() {
    let store = history().await;
    let assets = assets().await;
    for (rule, noted) in [("other.test", true), ("192.0.2.10", false)] {
        let scope = SharedScope::new(Scope::new().include(ScopeRule::host(rule).unwrap()));
        let g = Graph::new(&store)
            .with_assets(&assets)
            .with_scope(scope)
            .with_orchestration(orchestration());
        let card = g
            .card(&CardKey::of(NodeId::Service {
                host: "192.0.2.10".into(),
                port: 445,
            }))
            .await
            .unwrap();
        for p in next(&card)
            .iter()
            .filter(|p| p.enabled() && matches!(p.action, PivotAction::Orchestrate(_)))
        {
            assert_eq!(
                p.note.as_deref(),
                noted.then_some(OUT_OF_SCOPE_NOTE),
                "{rule}: {p:?}"
            );
        }
    }
}

/// QA-2263: a path a tool found and nobody requested says so (the tool,
/// its status, when) and offers to request it in Recast; it is never an
/// empty card.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unseen_path_says_who_found_it_and_offers_recast() {
    let store = history().await;
    let assets = assets().await;
    let doc = br#"{"commandline":"ffuf -u https://192.0.2.10/FUZZ","results":[
        {"url":"https://192.0.2.10/backup","status":200}]}"#;
    assets
        .import_bytes_with(
            "f.json",
            doc.to_vec(),
            crate::assets::OriginPolicy::Decided { add: Vec::new() },
        )
        .await
        .unwrap();
    let g = Graph::new(&store).with_assets(&assets);
    let card = g
        .card(&CardKey::of(NodeId::Endpoint {
            origin: "https://192.0.2.10".into(),
            path: "/backup".into(),
        }))
        .await
        .unwrap();
    let facts = card.section(&SectionKind::Facts).expect("facts");
    let source = facts
        .rows
        .iter()
        .find_map(|r| match r {
            CardRow::Fact {
                kind: FactKind::Source,
                value: FactValue::Text(t),
                ..
            } => Some(t.clone()),
            _ => None,
        })
        .expect("a source fact");
    assert_eq!(source, "found by ffuf import 200 · not requested yet");
    assert!(facts.rows.iter().any(|r| matches!(
        r,
        CardRow::Fact {
            kind: FactKind::Seen,
            ..
        }
    )));
    assert!(next(&card).iter().any(|p| matches!(
        &p.action,
        PivotAction::SendUrlToRecast { url, .. } if url == "https://192.0.2.10/backup"
    )));
    // A path nobody found or requested still says so.
    let card = g
        .card(&CardKey::of(NodeId::Endpoint {
            origin: "https://192.0.2.10".into(),
            path: "/nothing".into(),
        }))
        .await
        .unwrap();
    assert!(card.section(&SectionKind::Facts).is_some(), "{card:?}");
}

/// QA-2913: the store lists a service's nxc results newest first and the
/// card reads the newest one. It read the oldest, so a second run changed
/// nothing on the card.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_smb_fact_reads_the_newest_nxc_result() {
    use crate::assets::{FinishedJob, SmbResult, StoredBlob};
    use crate::jobs::{JobId, JobState, JobSummary};
    use crate::tools::Discovery;

    let store = history().await;
    let assets = assets().await;
    let svc = assets
        .services(None)
        .await
        .unwrap()
        .into_iter()
        .find(|s| s.port == 445)
        .expect("the SMB service");
    // Two runs: the first reads `signing not required`, the second (the
    // newest) `signing required`.
    for (n, signing) in [(1, false), (2, true)] {
        let job = JobSummary {
            id: JobId(0),
            action_id: "smb.nxc.signing".to_owned(),
            action_version: 1,
            label: "nxc".to_owned(),
            tool: "nxc".to_owned(),
            target: "192.0.2.10:445".to_owned(),
            hosts: Vec::new(),
            state: JobState::Queued,
            queued: std::time::SystemTime::now(),
            started: None,
            ended: None,
            exit_code: None,
            signal: None,
            timed_out: false,
            display_command: "nxc".to_owned(),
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
        let id = assets.insert_job(job, Vec::new(), None).await.unwrap();
        assets
            .finish_job(
                id,
                FinishedJob {
                    state: JobState::Done,
                    ended_us: n,
                    exit_code: Some(0),
                    signal: None,
                    timed_out: false,
                    cancelled: false,
                    error: None,
                    output: StoredBlob::default(),
                    transcript: StoredBlob::default(),
                    parsed: vec![Discovery::Smb(Box::new(SmbResult {
                        host: "192.0.2.10".to_owned(),
                        port: Some(445),
                        signing_required: Some(signing),
                        ..SmbResult::default()
                    }))],
                    truncated: false,
                },
            )
            .await
            .unwrap();
    }
    assert_eq!(assets.smb_results(svc.id).await.unwrap().len(), 2);
    let g = Graph::new(&store).with_assets(&assets);
    let card = g
        .card(&CardKey::of(NodeId::Service {
            host: "192.0.2.10".into(),
            port: 445,
        }))
        .await
        .unwrap();
    let smb: Vec<String> = card
        .section(&SectionKind::Facts)
        .expect("facts")
        .rows
        .iter()
        .filter_map(|r| match r {
            CardRow::Fact {
                kind: FactKind::Smb,
                value: FactValue::Text(t),
                ..
            } => Some(t.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(smb, ["signing required"], "{card:?}");
}

/// Playtest F4: a job run from the Jobs form (no service) that filed
/// results is on the cards: the service's Jobs (its SMB row's job) and the
/// host's Jobs (a subfinder name it filed).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn f4_jobs_that_filed_results_are_on_the_cards() {
    use crate::assets::{FinishedJob, SmbResult, StoredBlob};
    use crate::jobs::{JobId, JobState, JobSummary};
    use crate::tools::Discovery;

    let store = history().await;
    let assets = assets().await;
    let mut ids = Vec::new();
    for (tool, hosts, parsed) in [
        (
            "nxc",
            vec!["192.0.2.10".to_owned()],
            Discovery::Smb(Box::new(SmbResult {
                host: "192.0.2.10".to_owned(),
                port: Some(445),
                signing_required: Some(false),
                ..SmbResult::default()
            })),
        ),
        (
            "subfinder",
            vec!["acme.test".to_owned()],
            Discovery::Subdomain {
                name: "dev.acme.test".to_owned(),
                source: None,
            },
        ),
    ] {
        let job = JobSummary {
            id: JobId(0),
            action_id: tool.to_owned(),
            action_version: 1,
            label: tool.to_owned(),
            tool: tool.to_owned(),
            target: hosts[0].clone(),
            hosts,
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
        };
        let id = assets.insert_job(job, Vec::new(), None).await.unwrap();
        assets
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
                    parsed: vec![parsed],
                    truncated: false,
                },
            )
            .await
            .unwrap();
        assets.file_job_results(id).await.unwrap().unwrap();
        ids.push(id.0);
    }
    let g = Graph::new(&store).with_assets(&assets);
    let jobs_of = |card: &Card| -> Vec<i64> {
        card.section(&SectionKind::Jobs)
            .map(|s| {
                s.rows
                    .iter()
                    .filter_map(|r| match r {
                        CardRow::Job { id, .. } => Some(*id),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    let svc = g
        .card(&CardKey::of(NodeId::Service {
            host: "192.0.2.10".into(),
            port: 445,
        }))
        .await
        .unwrap();
    assert_eq!(jobs_of(&svc), [ids[0]], "{svc:?}");
    let host = g
        .card(&CardKey::of(NodeId::Host("dev.acme.test".into())))
        .await
        .unwrap();
    assert_eq!(jobs_of(&host), [ids[1]], "{host:?}");
    // The scanned host's own card: its service's job is on the service's
    // card, not here.
    let other = g
        .card(&CardKey::of(NodeId::Host("192.0.2.10".into())))
        .await
        .unwrap();
    assert!(jobs_of(&other).is_empty(), "{other:?}");
}

/// ST0.d (QA-2776): a service that is not HTTP lists its discovered URLs
/// too once it has some (an ffuf run pointed at an SMB port); with none
/// the card has no URLs section.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_non_http_service_lists_its_discovered_urls() {
    use crate::assets::{FinishedJob, StoredBlob};
    use crate::jobs::{JobId, JobState, JobSummary};
    use crate::tools::Discovery;

    let store = history().await;
    let assets = assets().await;
    let svc = assets
        .services(None)
        .await
        .unwrap()
        .into_iter()
        .find(|s| s.port == 445)
        .expect("the SMB service");
    let key = CardKey::of(NodeId::Service {
        host: "192.0.2.10".into(),
        port: 445,
    });
    let card = Graph::new(&store)
        .with_assets(&assets)
        .card(&key)
        .await
        .unwrap();
    assert!(card.section(&SectionKind::Urls).is_none(), "{card:?}");
    let job = JobSummary {
        id: JobId(0),
        action_id: "http.ffuf.common".to_owned(),
        action_version: 1,
        label: "ffuf".to_owned(),
        tool: "ffuf".to_owned(),
        target: "192.0.2.10:445".to_owned(),
        hosts: vec!["192.0.2.10".to_owned()],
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
    let id = assets.insert_job(job, Vec::new(), None).await.unwrap();
    assets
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
                    url: "http://192.0.2.10:445/admin".to_owned(),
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
    assets.file_job_results(id).await.unwrap();
    assert_eq!(assets.discovered_urls(svc.id).await.unwrap().len(), 1);
    let card = Graph::new(&store)
        .with_assets(&assets)
        .card(&key)
        .await
        .unwrap();
    let urls = card.section(&SectionKind::Urls).expect("a URLs section");
    assert_eq!(
        urls.rows,
        [CardRow::Urls {
            found: Count::Exact(1),
            ok: 1
        }]
    );
}
