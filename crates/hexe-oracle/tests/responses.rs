//! Custom responses on loopback (K10): a real server over cleartext HTTP,
//! driven with raw requests, so that what is asserted is what is on the wire,
//! and then by HEXE's own client and poller.
#![allow(clippy::unwrap_used)]

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use hexe_core::oast::hexe_oracle::{HexeOracleBackend, HexeOracleConfig};
use hexe_core::oast::responses::{self, LinkResponse, LinkState, Phase, Support};
use hexe_core::oast::{
    OastPoller, OastQuery, OastStore, Payload, PayloadOptions, PollerConfig, PollerHandle,
};
use proptest::prelude::*;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;

const DOMAIN: &str = "oast.test";
const TOKEN: &str = "access-token";
const DEFAULT_BODY: &str = "hexe-oracle\n";
const NONCE: &str = "abcdefghijklm";

/// A server on `dir`'s state; `extra` goes under `[responses]`.
async fn start(dir: &Path, token: Option<&str>, extra: &str) -> (hexe_oracle::Running, SocketAddr) {
    start_at(SocketAddr::from(([127, 0, 0, 1], 0)), dir, token, extra).await
}

async fn start_at(
    addr: SocketAddr,
    dir: &Path,
    token: Option<&str>,
    extra: &str,
) -> (hexe_oracle::Running, SocketAddr) {
    let token_line = match token {
        Some(token) => {
            let file = dir.join("token");
            std::fs::write(&file, token).unwrap();
            format!("api_token_file = {:?}", file.display().to_string())
        }
        None => String::new(),
    };
    let text = format!(
        r#"
domain = "{DOMAIN}"
state_dir = {state:?}
{token_line}
[listen]
http = "{addr}"
[api]
allow_plain_http = true
[limits]
api_per_sec_per_ip = 1000.0
api_burst_per_ip = 1000.0
[responses]
{extra}
"#,
        state = dir.join("state").display().to_string(),
    );
    let path = dir.join("config.toml");
    std::fs::write(&path, text).unwrap();
    let running = hexe_oracle::start(hexe_oracle::Config::load(&path).unwrap())
        .await
        .unwrap();
    let addr = running.bound.http.unwrap();
    (running, addr)
}

/// Sends `raw` and reads the answer to its end.
async fn send(addr: SocketAddr, raw: &[u8]) -> Vec<u8> {
    let mut s = TcpStream::connect(addr).await.unwrap();
    s.write_all(raw).await.unwrap();
    let mut out = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), s.read_to_end(&mut out))
        .await
        .unwrap()
        .unwrap();
    out
}

fn split(answer: &[u8]) -> (String, Vec<u8>) {
    let end = hexe_oracle::http::head_end(answer).unwrap();
    (
        String::from_utf8(answer[..end].to_vec()).unwrap(),
        answer[end..].to_vec(),
    )
}

/// What a visitor of `path` on `host` gets.
async fn visit(addr: SocketAddr, host: &str, path: &str) -> (String, String) {
    let raw = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n");
    let (head, body) = split(&send(addr, raw.as_bytes()).await);
    (head, String::from_utf8(body).unwrap())
}

/// One client of the API.
struct Client {
    addr: SocketAddr,
    key: [u8; 32],
    token: Option<&'static str>,
}

struct Answer {
    status: u16,
    etag: Option<String>,
    json: Value,
}

impl Client {
    fn new(addr: SocketAddr, n: u8) -> Self {
        Self {
            addr,
            key: [n; 32],
            token: Some(TOKEN),
        }
    }

    fn host(&self, nonce: &str) -> String {
        let id = hexe_oracle::correlate::correlation_id(&self.key);
        format!("{id}{nonce}.{DOMAIN}")
    }

    async fn call(&self, method: &str, endpoint: &str, headers: &str, body: &[u8]) -> Answer {
        let key = STANDARD.encode(self.key);
        let token = self
            .token
            .map_or(String::new(), |t| format!("X-Hexe-Oracle-Token: {t}\r\n"));
        let mut raw = format!(
            "{method} /_oracle/v1/{endpoint} HTTP/1.1\r\nHost: {DOMAIN}\r\nAuthorization: Bearer {key}\r\n{token}{headers}Content-Length: {}\r\n\r\n",
            body.len()
        )
        .into_bytes();
        raw.extend_from_slice(body);
        let (head, body) = split(&send(self.addr, &raw).await);
        Answer {
            status: head.split(' ').nth(1).unwrap().parse().unwrap(),
            etag: head
                .lines()
                .find_map(|l| l.strip_prefix("ETag: "))
                .map(str::to_owned),
            json: serde_json::from_slice(&body).unwrap(),
        }
    }

    async fn register(&self) {
        assert_eq!(self.call("POST", "register", "", b"").await.status, 200);
    }

    async fn put(&self, version: u64, rules: Value) -> Answer {
        let body = serde_json::to_vec(&json!({ "rules": rules })).unwrap();
        let if_match = format!("If-Match: \"{version}\"\r\n");
        self.call("PUT", "responses", &if_match, &body).await
    }

    async fn get(&self) -> Answer {
        self.call("GET", "responses", "", b"").await
    }
}

fn redirect(nonce: &str) -> Value {
    json!({
        "id": nonce,
        "match": {"payload_id": nonce, "custom": null, "host": null, "method": null, "path": null},
        "response": {
            "status": 302, "reason": null, "content_type": "text/html",
            "headers": [{"name": "Location", "value": "https://example.org/landing"}],
            "body": STANDARD.encode("moved\n"),
        },
    })
}

#[tokio::test]
async fn health_names_the_feature_or_says_why_not() {
    for (token, extra, features, enabled, why) in [
        (
            Some(TOKEN),
            "",
            json!(["oracle_responses"]),
            true,
            json!(null),
        ),
        (
            None,
            "enabled = true",
            json!(["oracle_responses"]),
            true,
            json!(null),
        ),
        (None, "", json!([]), false, json!("no_access_token")),
        (
            Some(TOKEN),
            "enabled = false",
            json!([]),
            false,
            json!("switched_off"),
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (_server, addr) = start(dir.path(), token, extra).await;
        let c = Client::new(addr, 1);
        let health = c.call("GET", "health", "", b"").await.json;
        assert_eq!(health["service"], "hexe-oracle");
        assert_eq!(health["features"], features);
        assert_eq!(
            health["oracle_responses"],
            json!({ "enabled": enabled, "why": why })
        );
        c.register().await;
        for answer in [c.get().await, c.put(0, json!([])).await] {
            assert_eq!(answer.status, if enabled { 200 } else { 403 });
            if !enabled {
                assert_eq!(answer.json["code"], "responses_off");
            }
        }
    }
}

#[tokio::test]
async fn a_link_answers_what_its_client_set_and_the_hit_keeps_the_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let (_server, addr) = start(dir.path(), Some(TOKEN), "").await;
    let c = Client::new(addr, 1);
    c.register().await;
    let first = c.get().await;
    assert_eq!((first.status, first.etag.as_deref()), (200, Some("\"0\"")));
    let saved = c.put(0, json!([redirect(NONCE)])).await;
    assert_eq!((saved.status, saved.etag.as_deref()), (200, Some("\"1\"")));
    assert_eq!(saved.json["version"], 1);
    assert_eq!(saved.json["rules"], json!([redirect(NONCE)]));
    assert_eq!(c.get().await.json, saved.json);

    let expected = "HTTP/1.1 302 Found\r\nContent-Type: text/html\r\nLocation: https://example.org/landing\r\nContent-Length: 6\r\nConnection: close\r\n\r\n";
    let host = c.host(NONCE);
    let (head, body) = visit(addr, &host, "/any/path?x=1").await;
    assert_eq!((head.as_str(), body.as_str()), (expected, "moved\n"));
    // More labels, custom text, capitals and a port are the same link.
    let custom = host.replace(NONCE, &format!("{NONCE}ssrf1"));
    for host in [
        format!("a.b.{host}"),
        custom,
        format!("{}:8080", host.to_uppercase()),
    ] {
        assert_eq!(visit(addr, &host, "/").await.1, "moved\n", "{host}");
    }
    let raw = format!("HEAD / HTTP/1.1\r\nHost: {host}\r\n\r\n");
    assert_eq!(send(addr, raw.as_bytes()).await, expected.as_bytes());

    // Everyone else's link and every other link of this client.
    let other = Client::new(addr, 2);
    other.register().await;
    for host in [c.host("bbbbbbbbbbbbb"), other.host(NONCE)] {
        let (head, body) = visit(addr, &host, "/").await;
        assert!(head.starts_with("HTTP/1.1 200 OK\r\nServer: hexe-oracle\r\n"));
        assert_eq!(body, DEFAULT_BODY, "{host}");
    }

    let hits = c.call("GET", "poll?after=0", "", b"").await.json;
    let hits = hits["interactions"].as_array().unwrap();
    let sent = |i: usize| {
        STANDARD
            .decode(hits[i]["response"].as_str().unwrap())
            .unwrap()
    };
    assert_eq!(hits.len(), 6);
    assert_eq!(sent(0), format!("{expected}moved\n").as_bytes());
    assert_eq!(sent(4), expected.as_bytes(), "HEAD: no body was sent");
    assert!(sent(5).ends_with(DEFAULT_BODY.as_bytes()));
}

// A custom response stays on its payload's own host. Anywhere else it would
// be content under a name the operator and others use.
#[tokio::test]
async fn a_payload_outside_the_host_gets_the_fixed_answer() {
    let dir = tempfile::tempdir().unwrap();
    let (_server, addr) = start(dir.path(), Some(TOKEN), "").await;
    let c = Client::new(addr, 1);
    c.register().await;
    c.put(0, json!([redirect(NONCE)])).await;
    let host = c.host(NONCE);
    let label = host.split('.').next().unwrap();
    for (at, path) in [
        (DOMAIN.to_owned(), format!("/{label}")),
        (format!("www.{DOMAIN}"), format!("/{label}?x={host}")),
        (format!("{label}.www.{DOMAIN}"), "/".to_owned()),
        (format!("{host}.example.org"), "/".to_owned()),
        ("127.0.0.1".to_owned(), format!("/{label}")),
        // Two hosts in one request: neither is certain.
        (format!("{host}\r\nHost: {DOMAIN}"), "/".to_owned()),
        (host.clone(), format!("http://{DOMAIN}/")),
    ] {
        assert_eq!(visit(addr, &at, &path).await.1, DEFAULT_BODY, "{at} {path}");
    }
    let raw = format!("GET /{label} HTTP/1.0\r\n\r\n");
    assert!(send(addr, raw.as_bytes())
        .await
        .ends_with(DEFAULT_BODY.as_bytes()));
    // They are hits all the same.
    let hits = c.call("GET", "poll?after=0", "", b"").await.json;
    assert_eq!(hits["interactions"].as_array().unwrap().len(), 8);
}

#[tokio::test]
async fn api_paths_on_a_payload_host_keep_the_fixed_answer() {
    let dir = tempfile::tempdir().unwrap();
    let (_server, addr) = start(dir.path(), Some(TOKEN), "").await;
    let c = Client::new(addr, 1);
    c.register().await;
    c.put(0, json!([redirect(NONCE)])).await;
    let host = c.host(NONCE);
    for path in [
        "/_oracle/v1/health",
        "/_oracle/v1/poll",
        "/_ORACLE/v1/health",
        "/%5foracle/v1/health",
        "/%255Foracle/v1/health",
        "/%255f%254F%2552acle/v1/health",
        "//_oracle/v1/health",
        "/./_oracle/v1/health",
        "/a/../_oracle/v1/health",
        "/%2f_oracle/v1/health",
    ] {
        let (head, body) = visit(addr, &host, path).await;
        assert!(head.starts_with("HTTP/1.1 200 "), "{path}: {head}");
        assert_eq!(body, DEFAULT_BODY, "{path}");
    }
    assert_eq!(visit(addr, &host, "/oracle/v1/health").await.1, "moved\n");
}

#[tokio::test]
async fn a_list_opens_with_its_key_and_changes_with_the_token() {
    let dir = tempfile::tempdir().unwrap();
    let (_server, addr) = start(dir.path(), Some(TOKEN), "").await;
    let mut c = Client::new(addr, 1);
    // Not registered: like a poll.
    assert_eq!(c.get().await.status, 404);
    assert_eq!(c.put(0, json!([])).await.status, 404);
    c.register().await;
    for token in [None, Some("wrong")] {
        c.token = token;
        let refused = c.put(0, json!([redirect(NONCE)])).await;
        assert_eq!(refused.status, 401);
        assert_eq!(refused.json["code"], "invalid_token");
        assert_eq!(
            c.get().await.json["version"],
            0,
            "reading needs the key only"
        );
    }
    c.token = Some(TOKEN);
    c.put(0, json!([redirect(NONCE)])).await;

    // Another client reads and writes its own list, never this one.
    let other = Client::new(addr, 2);
    other.register().await;
    assert_eq!(other.get().await.json["rules"], json!([]));
    other.put(0, json!([])).await;
    assert_eq!(c.get().await.json["rules"], json!([redirect(NONCE)]));
    let raw = format!("GET /_oracle/v1/responses HTTP/1.1\r\nHost: {DOMAIN}\r\n\r\n");
    let (head, _) = split(&send(addr, raw.as_bytes()).await);
    assert!(head.starts_with("HTTP/1.1 401 "), "{head}");

    // It ends with the registration.
    assert_eq!(c.call("POST", "deregister", "", b"").await.status, 200);
    assert_eq!(visit(addr, &c.host(NONCE), "/").await.1, DEFAULT_BODY);
    c.register().await;
    assert_eq!(c.get().await.json["version"], 0);
}

#[tokio::test]
async fn a_writer_names_the_version_it_read() {
    let dir = tempfile::tempdir().unwrap();
    let (_server, addr) = start(dir.path(), Some(TOKEN), "").await;
    let c = Client::new(addr, 1);
    c.register().await;
    let body = serde_json::to_vec(&json!({ "rules": [redirect(NONCE)] })).unwrap();
    let missing = c.call("PUT", "responses", "", &body).await;
    assert_eq!(missing.status, 428);
    assert_eq!(missing.json["code"], "precondition_required");
    for bad in ["0", "*", "W/\"0\""] {
        let header = format!("If-Match: {bad}\r\n");
        let answer = c.call("PUT", "responses", &header, &body).await;
        assert_eq!(answer.status, 400, "{bad}");
    }
    assert_eq!(c.put(0, json!([redirect(NONCE)])).await.status, 200);
    let stale = c.put(0, json!([])).await;
    assert_eq!((stale.status, stale.etag.as_deref()), (409, Some("\"1\"")));
    assert_eq!(stale.json["code"], "version_conflict");
    assert_eq!(visit(addr, &c.host(NONCE), "/").await.1, "moved\n");

    let broken = c.put(1, json!([redirect(NONCE), {"id": "x"}])).await;
    assert_eq!(broken.status, 422);
    assert_eq!(broken.json["code"], "invalid_request");
    assert_eq!(broken.json["details"]["rule_index"], 1);
    let not_json = c
        .call("PUT", "responses", "If-Match: \"1\"\r\n", b"{")
        .await;
    assert_eq!(not_json.json["code"], "invalid_json");
}

#[tokio::test]
async fn limits_are_refused_with_their_number() {
    let dir = tempfile::tempdir().unwrap();
    let (_server, addr) = start(
        dir.path(),
        Some(TOKEN),
        "max_per_client = 2\nmax_body_bytes = 1048576\nmax_client_bytes = 2000000",
    )
    .await;
    let c = Client::new(addr, 1);
    c.register().await;
    let nonce = |i: usize| format!("aaaaaaaaaaaa{i}");
    let many: Vec<Value> = (0..3).map(|i| redirect(&nonce(i))).collect();
    let refused = c.put(0, json!(many)).await;
    assert_eq!(refused.status, 507);
    assert_eq!(refused.json["code"], "quota_exceeded");
    assert_eq!(
        refused.json["details"],
        json!({ "limit": "max_per_client", "cap": 2 })
    );
    // A list may be larger than a captured request (1 MiB by default).
    let sized = |i: usize, bytes: usize| {
        let mut rule = redirect(&nonce(i));
        rule["response"]["body"] = json!(STANDARD.encode(vec![b'x'; bytes]));
        rule
    };
    assert_eq!(c.put(0, json!([sized(0, 1 << 20)])).await.status, 200);
    assert_eq!(visit(addr, &c.host(&nonce(0)), "/").await.1.len(), 1 << 20);
    let refused = c.put(1, json!([sized(0, (1 << 20) + 1)])).await;
    assert_eq!(refused.status, 413);
    assert_eq!(
        refused.json["details"],
        json!({ "limit": "max_body_bytes", "cap": 1_048_576, "rule_index": 0 })
    );
    // Larger than what is read: the reason still arrives.
    let refused = c
        .put(1, json!([sized(0, 1 << 20), sized(1, 1 << 20)]))
        .await;
    assert_eq!(refused.status, 413);
    assert_eq!(
        refused.json["details"],
        json!({ "limit": "max_client_bytes", "cap": 2_000_000 })
    );
    assert_eq!(c.get().await.json["version"], 1);
}

// The project's payloads are planted for days: the server answers for them
// whether HEXE runs or not, and after its own restart.
#[tokio::test]
async fn responses_survive_a_restart_but_not_a_new_access_token() {
    let dir = tempfile::tempdir().unwrap();
    let (server, addr) = start(dir.path(), None, "enabled = true").await;
    let mut c = Client::new(addr, 1);
    c.token = None;
    c.register().await;
    c.put(0, json!([redirect(NONCE)])).await;
    server.shutdown().await;

    let (server, addr) = start(dir.path(), None, "enabled = true").await;
    assert_eq!(visit(addr, &c.host(NONCE), "/").await.1, "moved\n");
    server.shutdown().await;

    // The operator adds a token: what was saved before could be anyone's.
    let (server, addr) = start(dir.path(), Some(TOKEN), "").await;
    c.addr = addr;
    assert_eq!(visit(addr, &c.host(NONCE), "/").await.1, DEFAULT_BODY);
    assert_eq!(c.get().await.json["version"], 0);
    assert_eq!(c.put(0, json!([redirect(NONCE)])).await.status, 401);
    assert_eq!(visit(addr, &c.host(NONCE), "/").await.1, DEFAULT_BODY);
    c.token = Some(TOKEN);
    assert_eq!(c.put(0, json!([redirect(NONCE)])).await.status, 200);
    assert_eq!(visit(addr, &c.host(NONCE), "/").await.1, "moved\n");
    server.shutdown().await;

    let (_server, addr) = start(dir.path(), Some(TOKEN), "").await;
    assert_eq!(visit(addr, &c.host(NONCE), "/").await.1, "moved\n");
}

#[tokio::test]
async fn the_list_is_not_served_in_cleartext() {
    let dir = tempfile::tempdir().unwrap();
    let (server, _) = start(dir.path(), Some(TOKEN), "").await;
    server.shutdown().await;
    let path = dir.path().join("config.toml");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.replace("allow_plain_http = true", "")).unwrap();
    let server = hexe_oracle::start(hexe_oracle::Config::load(&path).unwrap())
        .await
        .unwrap();
    let c = Client::new(server.bound.http.unwrap(), 1);
    assert_eq!(c.get().await.status, 403);
    assert_eq!(c.put(0, json!([])).await.status, 403);
}

/// HEXE with the project in `dir`, polling the server at `addr`.
struct Hexe {
    poller: OastPoller,
    store: OastStore,
}

impl Hexe {
    async fn start(dir: &Path, addr: SocketAddr, token: Option<&str>) -> Self {
        let backend = HexeOracleBackend::new(HexeOracleConfig {
            server_url: Some(format!("http://{addr}")),
            token: token.map(str::to_owned),
            payload_domain: Some(DOMAIN.to_owned()),
            ..HexeOracleConfig::default()
        })
        .unwrap();
        let store = OastStore::open(dir.join("oast")).await.unwrap();
        store.responses().vouch(|_, _| true);
        let fast = PollerConfig {
            interval: Duration::from_millis(50),
            max_backoff: Duration::from_millis(100),
        };
        let (events, _) = mpsc::unbounded_channel();
        let poller = OastPoller::start(Arc::new(backend), store.clone(), fast, events)
            .await
            .unwrap();
        Self { poller, store }
    }

    fn handle(&self) -> PollerHandle {
        self.poller.handle()
    }

    async fn payload(&self) -> Payload {
        loop {
            let options = PayloadOptions::default();
            match self.handle().generate_payload(None, options, None) {
                Ok(payload) => return payload,
                Err(_) => tokio::time::sleep(Duration::from_millis(10)).await,
            }
        }
    }

    /// Waits until `payload`'s link is in a state `want`s.
    async fn until(&self, payload: &Payload, want: impl Fn(&LinkState) -> bool) -> LinkState {
        let mut views = self.store.responses().watch();
        let found = async {
            loop {
                let view = views.borrow_and_update().clone();
                if let Some(link) = view.links.get(payload.id()).filter(|l| want(l)) {
                    return link.clone();
                }
                views.changed().await.unwrap();
            }
        };
        tokio::time::timeout(Duration::from_secs(20), found)
            .await
            .unwrap()
    }

    async fn stop(self) {
        assert!(self.poller.shutdown(Duration::from_secs(10)).await);
    }
}

fn live(link: &LinkState) -> bool {
    matches!(link.phase, Phase::Live(_))
}

fn typed(status: &str, headers: &str, body: &str) -> LinkResponse {
    LinkResponse::from_text(status, headers.as_bytes(), body.as_bytes()).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn hexe_sets_a_response_and_the_link_answers_it() {
    let dir = tempfile::tempdir().unwrap();
    let (server, addr) = start(dir.path(), Some(TOKEN), "").await;
    let hexe = Hexe::start(dir.path(), addr, Some(TOKEN)).await;
    let (link, other) = (hexe.payload().await, hexe.payload().await);
    let host = |p: &Payload| p.to_string();
    let redirect = typed("302", "Location: https://example.org/landing", "moved\n");
    hexe.handle()
        .set_response(link.id(), Some(redirect.clone()), 0)
        .unwrap();
    let state = hexe.until(&link, live).await;
    assert_eq!((state.wanted, state.live), (Some(302), Some(302)));

    let expected = "HTTP/1.1 302 Found\r\nContent-Type: text/plain\r\nLocation: https://example.org/landing\r\nContent-Length: 6\r\nConnection: close\r\n\r\n";
    let got = visit(addr, &host(&link), "/").await;
    assert_eq!(got, (expected.to_owned(), "moved\n".to_owned()));
    assert_eq!(visit(addr, &host(&other), "/").await.1, DEFAULT_BODY);
    // The hit in the project has what was sent.
    let hits = loop {
        let query = OastQuery::all().by_payload(link.id().clone());
        let hits = hexe.store.query(query).await.unwrap();
        if !hits.is_empty() {
            break hits;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    let http = hits[0].interaction.http.as_ref().unwrap();
    let sent = http.response.as_ref().unwrap().as_bytes();
    assert_eq!(sent, format!("{expected}moved\n").as_bytes());

    // HEXE is closed and started again; the server loses everything.
    hexe.stop().await;
    assert_eq!(visit(addr, &host(&link), "/").await.1, "moved\n");
    server.shutdown().await;
    std::fs::remove_dir_all(dir.path().join("state")).unwrap();
    let (server, _) = start_at(addr, dir.path(), Some(TOKEN), "").await;
    assert_eq!(visit(addr, &host(&link), "/").await.1, DEFAULT_BODY);
    let hexe = Hexe::start(dir.path(), addr, Some(TOKEN)).await;
    hexe.until(&link, live).await;
    assert_eq!(visit(addr, &host(&link), "/").await.1, "moved\n");

    // Back to the default one.
    let seen = hexe.store.responses().open(link.id()).rev;
    hexe.handle().set_response(link.id(), None, seen).unwrap();
    hexe.until(&link, |l| live(l) && l.wanted.is_none()).await;
    assert_eq!(visit(addr, &host(&link), "/").await.1, DEFAULT_BODY);

    // The server goes away while HEXE runs, and comes back.
    server.shutdown().await;
    let seen = hexe.store.responses().open(link.id()).rev;
    hexe.handle()
        .set_response(link.id(), Some(redirect), seen)
        .unwrap();
    let waits = |l: &LinkState| matches!(l.phase, Phase::Failed { again: true, .. });
    hexe.until(&link, waits).await;
    let (_server, _) = start_at(addr, dir.path(), Some(TOKEN), "").await;
    hexe.until(&link, live).await;
    assert_eq!(visit(addr, &host(&link), "/").await.1, "moved\n");
    hexe.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn hexe_says_why_a_response_is_not_live() {
    let dir = tempfile::tempdir().unwrap();
    let why = |link: LinkState| match link.phase {
        Phase::Failed { why, again: false } => why,
        other => panic!("{other:?}"),
    };
    let refused = |l: &LinkState| matches!(l.phase, Phase::Failed { again: false, .. });
    // Registered while the server was open, the token came later.
    let (server, addr) = start(dir.path(), None, "enabled = true\nmax_body_bytes = 10").await;
    let hexe = Hexe::start(dir.path(), addr, None).await;
    let link = hexe.payload().await;
    let big = typed("200", "", "12345678901");
    let rev = hexe.handle().set_response(link.id(), Some(big), 0).unwrap();
    assert_eq!(
        why(hexe.until(&link, refused).await),
        "The body has 11 B, the server takes 10 B"
    );
    let small = typed("200", "", "1234567890");
    hexe.handle()
        .set_response(link.id(), Some(small), rev)
        .unwrap();
    hexe.until(&link, live).await;
    server.shutdown().await;

    let (server, _) = start_at(addr, dir.path(), Some(TOKEN), "").await;
    assert_eq!(
        why(hexe.until(&link, refused).await),
        "The server wants an access token · Settings › Oracle"
    );
    assert_eq!(visit(addr, &link.to_string(), "/").await.1, DEFAULT_BODY);
    hexe.stop().await;
    let hexe = Hexe::start(dir.path(), addr, Some("wrong")).await;
    assert_eq!(
        why(hexe.until(&link, refused).await),
        "The server refused the access token · Settings › Oracle"
    );
    hexe.stop().await;
    let hexe = Hexe::start(dir.path(), addr, Some(TOKEN)).await;
    hexe.until(&link, live).await;
    assert_eq!(visit(addr, &link.to_string(), "/").await.1, "1234567890");
    server.shutdown().await;

    let (_server, _) = start_at(addr, dir.path(), Some(TOKEN), "enabled = false").await;
    assert_eq!(
        why(hexe.until(&link, refused).await),
        "Switched off on the Oracle server"
    );
    let view = hexe.store.responses().watch().borrow().clone();
    assert_eq!(view.support, Some(Support::SwitchedOff));
    hexe.stop().await;
}

// The form starts from it: what it shows is what an untouched link sends.
#[tokio::test]
async fn hexes_default_response_is_the_servers() {
    let dir = tempfile::tempdir().unwrap();
    let (_server, addr) = start(dir.path(), Some(TOKEN), "").await;
    let (head, body) = visit(addr, "x.oast.test", "/").await;
    let default = LinkResponse::default();
    assert_eq!(body.as_bytes(), default.body);
    let mut lines: Vec<&str> = head.lines().filter(|l| !l.is_empty()).collect();
    assert_eq!(
        lines.remove(0),
        format!("HTTP/1.1 {}", default.status_text())
    );
    let length = format!("Content-Length: {}", body.len());
    let text = default.header_text();
    let mut want: Vec<&str> = text.lines().collect();
    want.extend([length.as_str(), "Connection: close"]);
    lines.sort_unstable();
    want.sort_unstable();
    assert_eq!(lines, want);
    for status in 0..=999 {
        assert_eq!(
            responses::standard_reason(status),
            hexe_oracle::responses::standard_reason(status)
        );
    }
}

proptest! {
    /// HEXE finds what the server would refuse, and nothing else.
    #[test]
    fn both_sides_refuse_the_same(
        status in 0u16..1000,
        reason in proptest::option::of("[ -~\\x00-\\x1f]{0,6}"),
        content_type in "[ -~\t]{0,6}",
        name in "[ -~]{0,4}|X-[a-z]{1,3}|Content-Length|content-type|Set-Cookie|TE|Clear-Site-Data|Upgrade",
        value in "[ -~\\x00-\\x1fé]{0,8}|a=b; ?[Dd]omain ?=x",
        long in prop_oneof![8 => Just(0usize), 1 => 60usize..70, 1 => 4090usize..4100],
    ) {
        let response = LinkResponse {
            status,
            reason,
            content_type,
            headers: vec![(name, format!("{value}{}", "x".repeat(long)))],
            body: Vec::new(),
        };
        let list = json!({"rules": [{
            "id": NONCE,
            "match": {"payload_id": NONCE},
            "response": serde_json::to_value(&response).unwrap(),
        }]});
        let limits = hexe_oracle::responses::Limits::default();
        let server = hexe_oracle::responses::parse_rules(list.to_string().as_bytes(), &limits);
        prop_assert_eq!(response.check().is_ok(), server.is_ok(), "{:?} {:?}", server, list);
    }
}
