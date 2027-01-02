//! Replay-as (BK 1.1) against an in-process shop with three roles. One of
//! its endpoints leaks: it checks that somebody is logged in, not who.
#![allow(clippy::unwrap_used, clippy::expect_used)] // test helpers fail loudly

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hexe_core::creds::Secret;
use hexe_core::history::{HistoryStore, StoreOptions};
use hexe_core::http::HttpMessage;
use hexe_core::net::{Client, ClientConfig, Scheme, Target};
use hexe_core::recast::CastGate;
use hexe_core::replay::{
    Compared, Identity, ReplayError, ReplayPlan, ReplayRow, Replayer, RowError,
};
use hexe_core::scope::{Scope, ScopeRule, SharedScope};
use hexe_core::send::{SendEngine, Throttle};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

struct Shop {
    addr: SocketAddr,
    seen: Arc<Mutex<Vec<String>>>,
}

impl Shop {
    fn target(&self) -> Target {
        Target::new(Scheme::Http, "127.0.0.1", self.addr.port())
    }
    fn origin(&self) -> String {
        format!("http://127.0.0.1:{}", self.addr.port())
    }
    fn seen(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }
}

/// `elsewhere`: where `/sso` sends everybody.
async fn shop(elsewhere: Option<String>) -> Shop {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    tokio::spawn(async move {
        while let Ok((mut tcp, _)) = listener.accept().await {
            let (log, elsewhere) = (log.clone(), elsewhere.clone());
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match tcp.read(&mut chunk).await {
                        Ok(n) if n > 0 => buf.extend_from_slice(&chunk[..n]),
                        _ => return,
                    }
                }
                let text = String::from_utf8_lossy(&buf).into_owned();
                log.lock().unwrap().push(text.clone());
                let role = ["admin", "user"]
                    .into_iter()
                    .find(|r| text.contains(&format!("session={r}-cookie")));
                let login = ("302 Found", "Location: /login\r\n".to_owned(), "");
                let (status, extra, body) = match (text.split(' ').nth(1).unwrap_or(""), role) {
                    ("/sso", _) => (
                        "302 Found",
                        format!("Location: {}\r\n", elsewhere.unwrap_or_default()),
                        "",
                    ),
                    (_, None) => login,
                    ("/admin/users", Some("user")) => ("403 Forbidden", String::new(), "no"),
                    ("/admin/users", _) => ("200 OK", String::new(), "all users"),
                    // The leak: any session will do.
                    ("/admin/export", _) => ("200 OK", String::new(), "all invoices"),
                    _ => ("404 Not Found", String::new(), ""),
                };
                let out = format!(
                    "HTTP/1.1 {status}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = tcp.write_all(out.as_bytes()).await;
            });
        }
    });
    Shop { addr, seen }
}

fn who(name: &str, origin: &str) -> Identity {
    Identity {
        name: name.to_owned(),
        origins: vec![origin.to_owned()],
        headers: vec![("X-Role-Key".to_owned(), Secret::new(format!("{name}-key")))],
        cookies: vec![("session".to_owned(), Secret::new(format!("{name}-cookie")))],
        remove_headers: Vec::new(),
        remove_cookies: Vec::new(),
        cookie_paths: Default::default(),
        hosts: vec!["shop.test".to_owned()],
    }
    .checked()
    .unwrap()
}

fn everyone(shop: &Shop) -> Vec<Identity> {
    vec![
        who("admin", &shop.origin()),
        who("user", &shop.origin()),
        Identity::logged_out(),
    ]
}

fn get(path: &str) -> HttpMessage {
    HttpMessage::request(
        format!("GET {path} HTTP/1.1\r\nHost: shop.test\r\nCookie: theme=dark; session=admin-cookie\r\nX-Role-Key: admin-key\r\n\r\n")
            .into_bytes(),
    )
}

fn replayer() -> Replayer {
    let client = Client::new(ClientConfig::default()).unwrap();
    Replayer::new(SendEngine::new(client)).with_timeout(Duration::from_secs(5))
}

fn plan(r: &Replayer, shop: &Shop, path: &str, original: &str) -> ReplayPlan {
    let ids = everyone(shop);
    let mut p = r.plan(&shop.target(), &get(path), &ids, &ids).unwrap();
    p.original = Some(HttpMessage::response(original.as_bytes().to_vec()));
    p
}

async fn run(r: &Replayer, p: &ReplayPlan, gate: CastGate<'_>) -> Vec<ReplayRow> {
    let mut rows = Vec::new();
    r.run(p, &|| gate, &CancellationToken::new(), &mut |row| {
        rows.push(row)
    })
    .await;
    rows
}

fn statuses(rows: &[ReplayRow]) -> Vec<u16> {
    rows.iter()
        .map(|r| r.answer.as_ref().unwrap().status_code().unwrap())
        .collect()
}

#[tokio::test]
async fn the_leaking_endpoint_answers_the_user_as_it_answers_the_admin() {
    let shop = shop(None).await;
    let r = replayer();
    let closed = plan(
        &r,
        &shop,
        "/admin/users",
        "HTTP/1.1 200 OK\r\n\r\nall users",
    );
    let rows = run(&r, &closed, CastGate::Unchecked).await;
    assert_eq!(statuses(&rows), [200, 403, 302]);
    assert_eq!(rows[0].compared, Some(Compared::Same));
    assert!(matches!(rows[1].compared, Some(Compared::Differs(d)) if d.status));

    let leaks = plan(
        &r,
        &shop,
        "/admin/export",
        "HTTP/1.1 200 OK\r\n\r\nall invoices",
    );
    let rows = run(&r, &leaks, CastGate::Unchecked).await;
    assert_eq!(statuses(&rows), [200, 200, 302]);
    assert_eq!(rows[1].compared, Some(Compared::Same));
    assert!(matches!(rows[2].compared, Some(Compared::Differs(_))));
}

#[tokio::test]
async fn what_was_planned_is_what_goes_out() {
    let shop = shop(None).await;
    let r = replayer();
    let p = plan(&r, &shop, "/admin/users", "HTTP/1.1 200 OK\r\n\r\n");
    assert!(shop.seen().is_empty(), "planning sent something");
    run(&r, &p, CastGate::Unchecked).await;
    let planned: Vec<String> = p
        .rows
        .iter()
        .map(|r| r.request.to_text_lossy().into_owned())
        .collect();
    assert_eq!(shop.seen(), planned);
    assert_eq!(
        planned[2],
        "GET /admin/users HTTP/1.1\r\nHost: shop.test\r\nCookie: theme=dark\r\n\r\n"
    );
}

/// A redirect to another origin is shown, not followed: the other origin
/// gets no request at all, so no credential.
#[tokio::test]
async fn a_redirect_carries_no_credential_to_another_origin() {
    let other = shop(None).await;
    let shop = shop(Some(format!("{}/admin/export", other.origin()))).await;
    let r = replayer();
    let p = plan(&r, &shop, "/sso", "HTTP/1.1 302 Found\r\n\r\n");
    let rows = run(&r, &p, CastGate::Unchecked).await;
    assert_eq!(statuses(&rows), [302, 302, 302]);
    assert_eq!(shop.seen().len(), 3);
    assert!(other.seen().is_empty(), "{:?}", other.seen());
}

#[tokio::test]
async fn an_identity_is_refused_for_another_origin_when_planned_and_when_sent() {
    let (shop, other) = (shop(None).await, shop(None).await);
    let r = replayer();
    let ids = everyone(&shop);
    let e = r
        .plan(&other.target(), &get("/admin/users"), &ids, &ids)
        .unwrap_err();
    assert!(matches!(e, ReplayError::WrongOrigin { .. }), "{e}");
    assert!(!e.to_string().contains("cookie") && !e.to_string().contains("-key"));
    // A plan whose target is changed after it was made.
    let mut p = plan(&r, &shop, "/admin/users", "HTTP/1.1 200 OK\r\n\r\n");
    p.target = other.target();
    let rows = run(&r, &p, CastGate::Unchecked).await;
    assert!(matches!(&rows[0].answer, Err(RowError::NotSent(_))));
    assert!(matches!(&rows[1].answer, Err(RowError::NotSent(_))));
    // Only the request that carries nothing went.
    let seen = other.seen();
    assert_eq!(seen.len(), 1);
    assert!(!seen[0].contains("session=") && !seen[0].contains("-key"));
}

#[tokio::test]
async fn the_scope_gate_is_the_one_of_a_cast() {
    let shop = shop(None).await;
    let elsewhere = Scope::new().include(ScopeRule::host("other.test").unwrap());
    let scope = SharedScope::new(elsewhere);
    let r = replayer().with_scope(scope.clone());
    let p = plan(&r, &shop, "/admin/users", "HTTP/1.1 200 OK\r\n\r\n");
    assert!(r.check(&p, CastGate::Enforced(None)).is_err());
    let rows = run(&r, &p, CastGate::Enforced(None)).await;
    assert!(rows
        .iter()
        .all(|r| matches!(&r.answer, Err(RowError::NotSent(_)))));
    assert!(shop.seen().is_empty());
    // Accepted for this target: sent.
    let t = shop.target();
    r.check(&p, CastGate::Enforced(Some(&t))).unwrap();
    assert_eq!(run(&r, &p, CastGate::Enforced(Some(&t))).await.len(), 3);
    assert_eq!(shop.seen().len(), 3);
    // Excluded: never, whatever was accepted.
    scope.set(Scope::new().exclude(ScopeRule::host("127.0.0.1").unwrap()));
    assert!(r.check(&p, CastGate::Enforced(Some(&t))).is_err());
    run(&r, &p, CastGate::Enforced(Some(&t))).await;
    assert_eq!(shop.seen().len(), 3);
}

#[tokio::test]
async fn requests_are_paced_and_a_cancel_sends_no_more() {
    let shop = shop(None).await;
    let r = replayer().with_throttle(Throttle::new(120, 0));
    let p = plan(&r, &shop, "/admin/users", "HTTP/1.1 200 OK\r\n\r\n");
    // Taken here, not between arrivals: load delays an arrival, and a late
    // first one brings the second closer. Two pauses are the least it takes.
    let start = Instant::now();
    run(&r, &p, CastGate::Unchecked).await;
    assert_eq!(shop.seen().len(), 3);
    let took = start.elapsed();
    assert!(took >= Duration::from_millis(240), "{took:?}");
    let cancel = CancellationToken::new();
    cancel.cancel();
    let mut rows = Vec::new();
    r.run(&p, &|| CastGate::Unchecked, &cancel, &mut |row| {
        rows.push(row)
    })
    .await;
    assert_eq!(rows.len(), 3);
    assert_eq!(shop.seen().len(), 3);
}

#[tokio::test]
async fn every_request_is_a_history_row_naming_its_identity() {
    let shop = shop(None).await;
    let store = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap();
    let r = replayer().with_history(store.clone());
    let p = plan(
        &r,
        &shop,
        "/admin/export",
        "HTTP/1.1 200 OK\r\n\r\nall invoices",
    );
    let rows = run(&r, &p, CastGate::Unchecked).await;
    for (row, name) in rows.iter().zip(["admin", "user", "logged out"]) {
        let rec = store.get(row.history.unwrap()).await.unwrap().unwrap();
        let origin = rec.summary.origin_ref.clone().unwrap();
        assert!(origin.ends_with(&format!("/as:{name}")), "{origin}");
        assert!(!origin.contains("cookie"));
    }
}

/// The connection is the identity's, the tenant is not: nothing of it goes.
#[tokio::test]
async fn a_request_for_another_host_is_not_sent_as_the_identity() {
    let shop = shop(None).await;
    let r = replayer();
    let ids = everyone(&shop);
    let line = "Cookie: session=admin-cookie\r\n";
    let get = |url: &str, more: &str| {
        HttpMessage::request(format!("GET {url} HTTP/1.1\r\n{more}{line}\r\n").into_bytes())
    };
    // Not one clear Host: nobody is sent anything.
    for (url, more) in [
        ("http://other.test/admin/export", "Host: shop.test\r\n"),
        ("/admin/export", " Host: other.test\r\nHost: shop.test\r\n"),
        ("/admin/export", "Host: shop.test\r\nHost=other.test\r\n"),
        (
            "/admin/export",
            "Host: shop.test\r\n:authority: other.test\r\n",
        ),
        ("/admin/export", ""),
        ("@other.test/admin/export", "Host: shop.test\r\n"),
        ("http:other.test/admin/export", "Host: shop.test\r\n"),
        ("other.test/admin/export", "Host: shop.test\r\n"),
    ] {
        let e = r
            .plan(&shop.target(), &get(url, more), &ids, &ids)
            .unwrap_err();
        assert!(matches!(e, ReplayError::Malformed(_)), "{more:?}: {e}");
        // A plan whose bytes are changed after it was made.
        let mut p = plan(&r, &shop, "/admin/export", "HTTP/1.1 200 OK\r\n\r\n");
        p.rows.truncate(2);
        for row in &mut p.rows {
            row.request = get(url, more);
        }
        let rows = run(&r, &p, CastGate::Unchecked).await;
        assert!(rows
            .iter()
            .all(|r| matches!(&r.answer, Err(RowError::NotSent(_)))));
        assert!(shop.seen().is_empty());
    }
    for (url, host) in [("/admin/export", "other.test")] {
        let before = shop.seen().len();
        let text =
            format!("GET {url} HTTP/1.1\r\nHost: {host}\r\nCookie: session=admin-cookie\r\n\r\n");
        let request = HttpMessage::request(text.into_bytes());
        let p = r.plan(&shop.target(), &request, &ids, &ids).unwrap();
        let why = p.rows[0].refused.clone().unwrap();
        assert!(why.contains("other.test"), "{why}");
        assert!(!p.rows[0].request.to_text_lossy().contains("-key"));
        let rows = run(&r, &p, CastGate::Unchecked).await;
        assert!(matches!(&rows[0].answer, Err(RowError::NotSent(w)) if *w == why));
        assert!(matches!(&rows[1].answer, Err(RowError::NotSent(_))));
        let seen = shop.seen();
        assert_eq!(seen.len(), before + 1, "only logged out went");
        assert!(!seen[before].contains("session=") && !seen[before].contains("-key"));
    }
}

/// Scope switched on while a replay runs holds for its next request.
#[tokio::test]
async fn the_scope_is_asked_before_each_send() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let shop = shop(None).await;
    let elsewhere = Scope::new().include(ScopeRule::host("other.test").unwrap());
    let r = replayer().with_scope(SharedScope::new(elsewhere));
    let p = plan(&r, &shop, "/admin/users", "HTTP/1.1 200 OK\r\n\r\n");
    let on = AtomicBool::new(false);
    let gate = || match on.load(Ordering::SeqCst) {
        true => CastGate::Enforced(None),
        false => CastGate::Unchecked,
    };
    let mut rows = Vec::new();
    r.run(&p, &gate, &CancellationToken::new(), &mut |row| {
        on.store(true, Ordering::SeqCst);
        rows.push(row);
    })
    .await;
    assert!(rows[0].answer.is_ok());
    assert!(rows[1..]
        .iter()
        .all(|r| matches!(&r.answer, Err(RowError::NotSent(_)))));
    assert_eq!(shop.seen().len(), 1);
}

/// Bodies past the cap are compared and recorded, not held.
#[tokio::test]
async fn the_answers_of_a_run_share_one_memory_cap() {
    let shop = shop(None).await;
    let store = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap();
    let r = replayer().with_history(store.clone()).with_max_held(15);
    let original = "HTTP/1.1 200 OK\r\n\r\nall invoices";
    let p = plan(&r, &shop, "/admin/export", original);
    let rows = run(&r, &p, CastGate::Unchecked).await;
    let held: usize = rows
        .iter()
        .map(|r| r.answer.as_ref().unwrap().body().len())
        .sum();
    assert_eq!(held, 12);
    assert!(!rows[0].too_large && rows[1].too_large);
    assert_eq!(rows[1].body_len, 12);
    assert_eq!(rows[1].compared, Some(Compared::Same));
    let rec = store.get(rows[1].history.unwrap()).await.unwrap().unwrap();
    assert_eq!(rec.response.unwrap().body(), b"all invoices");
}

/// What the view holds already counts: rows sent one by one share the cap.
#[tokio::test]
async fn the_cap_counts_what_is_held_already() {
    let shop = shop(None).await;
    let r = replayer().with_max_held(15);
    let mut p = plan(&r, &shop, "/admin/export", "HTTP/1.1 200 OK\r\n\r\n");
    p.rows.truncate(1);
    let rows = run(&r, &p, CastGate::Unchecked).await;
    assert!(!rows[0].too_large);
    p.held = 12;
    let rows = run(&r, &p, CastGate::Unchecked).await;
    assert!(rows[0].too_large);
    assert!(rows[0].answer.as_ref().unwrap().body().is_empty());
}
