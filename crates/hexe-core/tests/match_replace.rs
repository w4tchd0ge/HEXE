//! Match and replace on the proxy (MR phase 1) end to end: the real proxy
//! with the rules before scope and the intercept hold, an in-process echo
//! origin on loopback, and the history store keeping the original next to
//! what was sent.
#![allow(clippy::unwrap_used, clippy::expect_used)] // test helpers fail loudly

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hexe_core::cert::CertAuthority;
use hexe_core::history::{HistoryStore, NewEntry, StoreOptions};
use hexe_core::hooks::rules::ProxyRules;
use hexe_core::hooks::{HookFile, HookOrigin, HookSet, SharedHooks};
use hexe_core::http::HttpMessage;
use hexe_core::intercept::{InterceptConfig, InterceptController, InterceptHandle};
use hexe_core::net::h1::{self, BodyReader};
use hexe_core::net::io::{BoxIo, BufConn};
use hexe_core::net::{Scheme, Target};
use hexe_core::proxy::{PassThrough, ProxyConfig, ProxyExchange, ProxyHandle, ProxyServer};
use hexe_core::proxy::{ProxyHooks, RewriterSlot};
use hexe_core::scope::{Scope, ScopeHooks, SharedScope};
use hexe_core::EngineEvent;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

const WAIT: Duration = Duration::from_secs(10);

const RULES: &str = r#"
[[hook]]
id = "no-gzip"
on = "pre-send"
tools = ["proxy"]
remove_header = "Accept-Encoding"

[[hook]]
id = "swap-role"
name = "Make me admin"
on = "pre-send"
tools = ["proxy"]
in_scope = true
replace = { in = "body", pattern = '"role":"user"', with = '"role":"admin"', literal = true }

[[hook]]
id = "off"
on = "pre-send"
enabled = false
tools = ["proxy"]
set_header = { name = "X-Off", value = "1" }

[[hook]]
id = "not-proxy"
on = "pre-send"
set_header = { name = "X-Recast-Only", value = "1" }
"#;

/// An HTTP/1.1 origin that records every request byte for byte and
/// answers `200 ok`.
async fn origin() -> (SocketAddr, Arc<Mutex<Vec<Vec<u8>>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let seen2 = seen.clone();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let seen = seen2.clone();
            tokio::spawn(async move {
                let mut conn = BufConn::new(Box::new(tcp) as BoxIo, None);
                while let Ok(head) = h1::read_head(&mut conn, 1 << 20, true).await {
                    let msg = HttpMessage::request(head.clone());
                    let mut reader = BodyReader::new(h1::request_framing(&msg).unwrap(), 1 << 20);
                    let Ok(body) = h1::read_body_limited(&mut conn, &mut reader, usize::MAX).await
                    else {
                        return;
                    };
                    let mut raw = head.to_vec();
                    raw.extend_from_slice(&body.raw);
                    seen.lock().unwrap().push(raw);
                    let resp = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
                    if conn.write_all(resp).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    (addr, seen)
}

struct Rig {
    _ca: tempfile::TempDir,
    origin: SocketAddr,
    seen: Arc<Mutex<Vec<Vec<u8>>>>,
    proxy: ProxyHandle,
    hooks: SharedHooks,
    intercept: InterceptHandle,
    rx: mpsc::UnboundedReceiver<EngineEvent>,
}

async fn rig(intercept_on: bool) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let ca = Arc::new(CertAuthority::load_or_create(dir.path()).unwrap());
    let (origin, seen) = origin().await;
    // In scope: the origin as `127.0.0.1`; `localhost` is not.
    let scope = SharedScope::new(
        Scope::new()
            .widened_for(&Target::new(Scheme::Http, "127.0.0.1", origin.port()))
            .unwrap(),
    );
    let hooks = SharedHooks::new(HookSet {
        global: HookFile::from_toml(RULES).unwrap(),
        project: HookFile::default(),
        ..HookSet::default()
    });
    let rules = ProxyRules::new(hooks.clone(), Some(scope.clone()));
    let (tx, rx) = mpsc::unbounded_channel();
    let controller = InterceptController::new(
        InterceptConfig {
            enabled: intercept_on,
            ..InterceptConfig::default()
        },
        Arc::new(PassThrough),
        tx.clone(),
    )
    .unwrap();
    let intercept = controller.handle();
    let chain: Arc<dyn ProxyHooks> = Arc::new(ScopeHooks::new(Arc::new(controller), scope));
    let config = ProxyConfig {
        listen: "127.0.0.1:0".parse().unwrap(),
        rewriter: RewriterSlot(Some(Arc::new(rules))),
        ..ProxyConfig::default()
    };
    let proxy = ProxyServer::start(config, ca, chain, tx).await.unwrap();
    Rig {
        _ca: dir,
        origin,
        seen,
        proxy,
        hooks,
        intercept,
        rx,
    }
}

impl Rig {
    async fn send(&self, host: &str, raw: &str) -> BufConn<BoxIo> {
        let tcp = TcpStream::connect(self.proxy.local_addr()).await.unwrap();
        let mut c = BufConn::new(Box::new(tcp) as BoxIo, Some(WAIT));
        let raw = raw.replace("{origin}", &format!("{host}:{}", self.origin.port()));
        c.write_all(raw.as_bytes()).await.unwrap();
        c
    }

    async fn exchange(&mut self) -> ProxyExchange {
        loop {
            match tokio::time::timeout(WAIT, self.rx.recv())
                .await
                .expect("timed out waiting for the exchange")
                .unwrap()
            {
                EngineEvent::ProxyExchange(x) => return *x,
                _ => continue,
            }
        }
    }
}

const POST: &str = "POST http://{origin}/api/me HTTP/1.1\r\nHost: {origin}\r\n\
Accept-Encoding: gzip, br\r\nContent-Type: application/json\r\nContent-Length: 15\r\n\r\n\
{\"role\":\"user\"}";

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

#[tokio::test]
async fn a_rule_rewrites_header_and_body_and_history_keeps_both() {
    let mut rig = rig(false).await;
    let _c = rig.send("127.0.0.1", POST).await;
    let x = rig.exchange().await;
    // The origin got the rewrite, framed right.
    let seen = rig.seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 1);
    let sent = text(&seen[0]);
    assert!(!sent.contains("Accept-Encoding"), "{sent}");
    assert!(sent.contains("Content-Length: 16\r\n"), "{sent}");
    assert!(sent.ends_with("{\"role\":\"admin\"}"), "{sent}");
    assert!(
        !sent.contains("X-Off") && !sent.contains("X-Recast-Only"),
        "{sent}"
    );
    // The exchange holds both, and the rules in order.
    assert_eq!(x.rewritten_by, ["no-gzip", "swap-role"]);
    assert_eq!(x.request.as_bytes(), &seen[0][..]);
    let original = x.request_original.clone().expect("original kept");
    assert!(text(original.as_bytes()).contains("Accept-Encoding: gzip, br"));
    assert!(text(original.as_bytes()).ends_with("{\"role\":\"user\"}"));
    // History stores the original beside the bytes sent.
    let store = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap();
    let rows = store
        .insert(vec![NewEntry::from_exchange(x)])
        .await
        .unwrap();
    assert_eq!(rows[0].rewritten_by.as_deref(), Some("no-gzip,swap-role"));
    let rec = store.get(rows[0].id).await.unwrap().unwrap();
    assert_eq!(
        rec.summary.rewritten_by.as_deref(),
        Some("no-gzip,swap-role")
    );
    assert_eq!(rec.request.as_bytes(), &seen[0][..]);
    assert_eq!(
        rec.request_original.map(|m| m.as_bytes().to_vec()),
        Some(original.as_bytes().to_vec())
    );
    // A deleted row takes its original along.
    store.delete(vec![rows[0].id]).await.unwrap();
    assert!(store.get(rows[0].id).await.unwrap().is_none());
}

#[tokio::test]
async fn disabled_and_out_of_scope_rules_leave_the_request_alone() {
    let mut rig = rig(false).await;
    rig.hooks
        .update(|s| assert!(s.set_enabled(HookOrigin::Global, "no-gzip", false)));
    // `localhost` is out of scope: the in-scope body rule leaves it alone,
    // the disabled header rule too, so nothing changed at all.
    let _c = rig.send("localhost", POST).await;
    let x = rig.exchange().await;
    assert!(x.request_original.is_none());
    assert!(x.rewritten_by.is_empty());
    let seen = rig.seen.lock().unwrap().clone();
    let sent = text(&seen[0]);
    assert!(sent.contains("Accept-Encoding: gzip, br"), "{sent}");
    assert!(sent.ends_with("{\"role\":\"user\"}"), "{sent}");
    let store = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap();
    let rows = store
        .insert(vec![NewEntry::from_exchange(x)])
        .await
        .unwrap();
    assert_eq!(rows[0].rewritten_by, None);
    let rec = store.get(rows[0].id).await.unwrap().unwrap();
    assert!(rec.request_original.is_none());
}

#[tokio::test]
async fn a_held_request_already_shows_the_rewrite() {
    let mut rig = rig(true).await;
    let _c = rig.send("127.0.0.1", POST).await;
    let summary = loop {
        match tokio::time::timeout(WAIT, rig.rx.recv())
            .await
            .expect("held")
            .unwrap()
        {
            EngineEvent::InterceptQueued { summary, .. } => break *summary,
            _ => continue,
        }
    };
    assert_eq!(summary.rewritten_by, ["no-gzip", "swap-role"]);
    let held = rig.intercept.get(summary.id).expect("held message");
    let held = text(held.as_bytes());
    assert!(!held.contains("Accept-Encoding"), "{held}");
    assert!(held.ends_with("{\"role\":\"admin\"}"), "{held}");
    // Nothing went out while it was held.
    assert!(rig.seen.lock().unwrap().is_empty());
    rig.intercept.forward(summary.id, None).unwrap();
    let x = rig.exchange().await;
    assert_eq!(x.rewritten_by, ["no-gzip", "swap-role"]);
    assert!(x.request_original.is_some());
    let seen = rig.seen.lock().unwrap().clone();
    assert!(text(&seen[0]).ends_with("{\"role\":\"admin\"}"));
}
