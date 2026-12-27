//! K2: the interactsh backend against an in-process mock interactsh server
//! that speaks the real protocol (RSA-OAEP-wrapped AES key, AES-256-CTR
//! entries). No test contacts a public server: every URL is loopback.
#![allow(clippy::unwrap_used, clippy::expect_used)] // mock server helpers fail loudly

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use aes::cipher::{BlockEncrypt, KeyInit};
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use rsa::pkcs8::DecodePublicKey;
use rsa::rand_core::{OsRng, RngCore};
use rsa::{Oaep, RsaPublicKey};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

use hexe_core::oast::interactsh::{InteractshBackend, InteractshClient, InteractshConfig};
use hexe_core::oast::{
    BackendState, BackendStatus, ClientState, DnsQueryType, HttpProtocol, InteractionFilter,
    InteractionKind, OastBackend, OastClient, OastError, Payload, PayloadOptions, SecretBytes,
    SecretKey,
};

const DOMAIN: &str = "oast.test";

struct Registered {
    secret: String,
    aes: [u8; 32],
    wrapped: String,
    pending: Vec<Value>,
}

/// What the mock does with the next requests.
#[derive(Clone)]
enum Mode {
    Normal,
    /// Answer every request with these raw bytes.
    Raw(Vec<u8>),
    /// Accept, read, never answer.
    Hang,
}

struct State {
    clients: HashMap<String, Registered>,
    token: Option<String>,
    auth_seen: Vec<(String, Option<String>)>,
    registrations: Vec<Value>,
    deregistrations: usize,
    mode: Mode,
    reject_register: Option<(u16, String)>,
}

struct Mock {
    addr: SocketAddr,
    state: Arc<Mutex<State>>,
    task: JoinHandle<()>,
}

impl Mock {
    async fn start() -> Self {
        Self::start_with_token(None).await
    }

    async fn start_with_token(token: Option<&str>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let state = Arc::new(Mutex::new(State {
            clients: HashMap::new(),
            token: token.map(str::to_owned),
            auth_seen: Vec::new(),
            registrations: Vec::new(),
            deregistrations: 0,
            mode: Mode::Normal,
            reject_register: None,
        }));
        let shared = Arc::clone(&state);
        let task = tokio::spawn(async move {
            loop {
                let Ok((sock, _)) = listener.accept().await else {
                    return;
                };
                let st = Arc::clone(&shared);
                tokio::spawn(async move {
                    let _ = serve(sock, st).await;
                });
            }
        });
        Self { addr, state, task }
    }

    fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    fn config(&self) -> InteractshConfig {
        InteractshConfig {
            server_url: Some(self.url()),
            payload_domain: Some(DOMAIN.into()),
            connect_timeout: Duration::from_secs(2),
            request_timeout: Duration::from_secs(3),
            ..InteractshConfig::default()
        }
    }

    fn backend(&self) -> InteractshBackend {
        InteractshBackend::new(self.config()).unwrap()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    fn set_mode(&self, mode: Mode) {
        self.lock().mode = mode;
    }

    /// Server restart: all registrations are forgotten.
    fn restart(&self) {
        self.lock().clients.clear();
    }

    /// Records a hit as interactsh does: finds a registered correlation id
    /// in a label that is exactly a 33-char id; drops hits nobody registered for.
    /// `full_id` is the labels up to and including the matching one.
    fn hit(&self, host: &str, mut interaction: Value) -> bool {
        let host = host.to_ascii_lowercase();
        let labels: Vec<&str> = host.split('.').collect();
        let mut st = self.lock();
        for (i, label) in labels.iter().enumerate() {
            // oast.fun (live test) records nothing for a label longer
            // than the 33-char id, so neither does the mock.
            if label.len() != 33 {
                continue;
            }
            for start in 0..=label.len() - 33 {
                let chunk = &label[start..start + 33];
                // interactsh's `isCorrelationID` (cidl 20): alphanumeric and
                // the correlation part parses with `xid.FromString`.
                if !chunk.bytes().all(|b| b.is_ascii_alphanumeric()) || !is_xid(&chunk[..20]) {
                    continue;
                }
                if let Some(client) = st.clients.get_mut(&chunk[..20]) {
                    interaction["unique-id"] = json!(chunk);
                    interaction["full-id"] = json!(labels[..=i].join("."));
                    client.pending.push(interaction);
                    return true;
                }
            }
        }
        false
    }

    fn dns_hit(&self, payload: &Payload, qtype: &str) -> bool {
        let host = payload.to_string();
        self.hit(
            &host,
            json!({
                "protocol": "dns",
                "q-type": qtype,
                "raw-request": format!(";; QUESTION SECTION:\n;{host}.\tIN\t {qtype}\n"),
                "raw-response": ";; ANSWER SECTION:\n",
                "remote-address": "192.0.2.53",
                "timestamp": "2026-10-31T12:00:00.5Z",
            }),
        )
    }

    fn http_hit(&self, payload: &Payload) -> bool {
        let host = payload.to_string();
        self.hit(
            &host,
            json!({
                "protocol": "http",
                "raw-request": format!("GET /ssrf?x=1 HTTP/1.1\r\nHost: {host}\r\nUser-Agent: victim\r\n\r\n"),
                "raw-response": "HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n",
                "remote-address": "198.51.100.20:54321",
                "timestamp": "2026-10-31T12:00:01+01:00",
            }),
        )
    }
}

impl Drop for Mock {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// What `rs/xid` v1.5 `FromString` accepts: 20 chars of `0-9a-v`, the
/// last one carrying a single bit (`0` or `g`).
fn is_xid(s: &str) -> bool {
    const ENC: &[u8] = b"0123456789abcdefghijklmnopqrstuv";
    s.len() == 20
        && s.bytes().all(|c| ENC.contains(&c))
        && matches!(s.as_bytes().last(), Some(b'0' | b'g'))
}

fn reply(status: u16, body: &Value) -> Vec<u8> {
    let body = body.to_string();
    format!(
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

/// AES-256-CTR as interactsh's server does it (Go `cipher.NewCTR`: the IV is
/// the first counter block, incremented big-endian across all 16 bytes).
fn encrypt(aes: &[u8; 32], plain: &[u8]) -> String {
    let mut iv = [0u8; 16];
    OsRng.fill_bytes(&mut iv);
    let cipher = aes::Aes256::new(aes.into());
    let mut counter = u128::from_be_bytes(iv);
    let mut body = plain.to_vec();
    for chunk in body.chunks_mut(16) {
        let mut block = aes::Block::from(counter.to_be_bytes());
        cipher.encrypt_block(&mut block);
        chunk
            .iter_mut()
            .zip(block.iter())
            .for_each(|(b, k)| *b ^= k);
        counter = counter.wrapping_add(1);
    }
    let mut out = iv.to_vec();
    out.extend_from_slice(&body);
    STANDARD.encode(out)
}

async fn serve(mut sock: TcpStream, state: Arc<Mutex<State>>) -> std::io::Result<()> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let head_end = loop {
        let n = sock.read(&mut tmp).await?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let request_line = lines.next().unwrap_or_default().to_owned();
    let mut content_length = 0usize;
    let mut auth = None;
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            match name.trim().to_ascii_lowercase().as_str() {
                "content-length" => content_length = value.trim().parse().unwrap_or(0),
                "authorization" => auth = Some(value.trim().to_owned()),
                _ => {}
            }
        }
    }
    while buf.len() < head_end + content_length {
        let n = sock.read(&mut tmp).await?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    let body = buf[head_end..].to_vec();
    let mut parts = request_line.split(' ');
    let method = parts.next().unwrap_or_default().to_owned();
    let target = parts.next().unwrap_or_default().to_owned();

    let mode = state.lock().unwrap().mode.clone();
    let out = match mode {
        Mode::Hang => {
            tokio::time::sleep(Duration::from_secs(3600)).await;
            return Ok(());
        }
        Mode::Raw(bytes) => bytes,
        Mode::Normal => handle(&state, &method, &target, auth, &body),
    };
    sock.write_all(&out).await?;
    sock.shutdown().await
}

fn handle(
    state: &Arc<Mutex<State>>,
    method: &str,
    target: &str,
    auth: Option<String>,
    body: &[u8],
) -> Vec<u8> {
    let mut st = state.lock().unwrap();
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    st.auth_seen.push((path.to_owned(), auth.clone()));
    if let Some(token) = &st.token {
        if auth.as_deref() != Some(token.as_str()) {
            return reply(401, &json!({"error": "unauthorized"}));
        }
    }
    match (method, path) {
        ("POST", "/register") => {
            if let Some((status, msg)) = st.reject_register.clone() {
                return reply(status, &json!({ "error": msg }));
            }
            let Ok(req) = serde_json::from_slice::<Value>(body) else {
                return reply(400, &json!({"error": "could not decode json body"}));
            };
            st.registrations.push(req.clone());
            let corr = req["correlation-id"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            let secret = req["secret-key"].as_str().unwrap_or_default().to_owned();
            if st.clients.contains_key(&corr) {
                return reply(
                    400,
                    &json!({"error": "correlation-id provided already exists"}),
                );
            }
            let pem_text = STANDARD
                .decode(req["public-key"].as_str().unwrap_or_default())
                .unwrap();
            let pem = pem::parse(pem_text).unwrap();
            assert_eq!(pem.tag(), "RSA PUBLIC KEY");
            let public = RsaPublicKey::from_public_key_der(pem.contents()).unwrap();
            let mut aes = [0u8; 32];
            OsRng.fill_bytes(&mut aes);
            let wrapped = STANDARD.encode(
                public
                    .encrypt(&mut OsRng, Oaep::new::<rsa::sha2::Sha256>(), &aes)
                    .unwrap(),
            );
            st.clients.insert(
                corr,
                Registered {
                    secret,
                    aes,
                    wrapped,
                    pending: Vec::new(),
                },
            );
            reply(200, &json!({"message": "registration successful"}))
        }
        ("GET", "/poll") => {
            let mut id = "";
            let mut secret = "";
            for pair in query.split('&') {
                match pair.split_once('=') {
                    Some(("id", v)) => id = v,
                    Some(("secret", v)) => secret = v,
                    _ => {}
                }
            }
            let Some(client) = st.clients.get_mut(id) else {
                return reply(
                    400,
                    &json!({"error": "could not get interactions: could not get correlation-id from cache"}),
                );
            };
            if client.secret != secret {
                return reply(
                    400,
                    &json!({"error": "could not get interactions: invalid secret key passed for user"}),
                );
            }
            let data: Vec<String> = client
                .pending
                .drain(..)
                .map(|v| encrypt(&client.aes, v.to_string().as_bytes()))
                .collect();
            reply(
                200,
                &json!({"data": data, "extra": null, "aes_key": client.wrapped, "tld_data": null}),
            )
        }
        ("POST", "/deregister") => {
            let req: Value = serde_json::from_slice(body).unwrap_or_default();
            let corr = req["correlation-id"].as_str().unwrap_or_default();
            let ok = st
                .clients
                .get(corr)
                .is_some_and(|c| Some(c.secret.as_str()) == req["secret-key"].as_str());
            if ok {
                st.clients.remove(corr);
                st.deregistrations += 1;
                reply(200, &json!({"message": "deregistration successful"}))
            } else {
                reply(400, &json!({"error": "could not deregister"}))
            }
        }
        _ => reply(404, &json!({"error": "not found"})),
    }
}

fn opts() -> PayloadOptions {
    PayloadOptions::default()
}

#[tokio::test]
async fn full_round_trip_dns_and_http() {
    let mock = Mock::start().await;
    let backend = mock.backend();
    let client = backend.create().await.unwrap();
    assert_eq!(client.status(), BackendStatus::Ok);

    // The registration carried our K1 correlation id and a UUID secret.
    {
        let st = mock.lock();
        let reg = &st.registrations[0];
        assert_eq!(
            reg["correlation-id"],
            json!(client.secret_key().correlation_id().as_str())
        );
        assert_eq!(reg["secret-key"].as_str().unwrap().len(), 36);
        // Real servers drop hits whose correlation is not an xid.
        assert!(is_xid(reg["correlation-id"].as_str().unwrap()));
    }

    let p = client.generate_payload(Some("Blind1"), opts()).unwrap();
    // Custom data in its own label: the server only attributes a label
    // that is exactly the id.
    assert_eq!(p.to_string(), format!("blind1.{}.oast.test", p.id()));
    assert_eq!(client.server().unwrap().address, DOMAIN);
    let one_label = format!("{}blind1.{DOMAIN}", p.id());
    assert!(!mock.hit(&one_label, json!({"protocol": "dns"})));
    assert!(mock.dns_hit(&p, "AAAA"));
    assert!(mock.http_hit(&p));

    let got = client.poll().await.unwrap();
    assert_eq!(got.len(), 2);
    let (dns, http) = (&got[0], &got[1]);
    assert_eq!(dns.kind, InteractionKind::Dns);
    assert_eq!(dns.payload_id, *p.id());
    assert_eq!(dns.custom_data.as_deref(), Some("blind1"));
    assert_eq!(dns.client_ip.to_string(), "192.0.2.53");
    let d = dns.dns.as_ref().unwrap();
    assert_eq!(d.qtype, DnsQueryType::Aaaa);
    assert!(String::from_utf8_lossy(&d.raw_query).contains("QUESTION SECTION"));

    assert_eq!(http.kind, InteractionKind::Http);
    assert_eq!(http.payload_id, *p.id());
    assert_eq!(http.custom_data.as_deref(), Some("blind1"));
    assert_eq!(http.client_ip.to_string(), "198.51.100.20");
    assert_eq!(http.client_port, 54321);
    let h = http.http.as_ref().unwrap();
    assert_eq!(h.protocol, HttpProtocol::Http);
    assert_eq!(h.request.path(), Some(&b"/ssrf"[..]));
    assert_eq!(h.response.as_ref().unwrap().status_code(), Some(200));
    assert_ne!(dns.id, http.id);
    assert_eq!(
        dns.at,
        std::time::SystemTime::UNIX_EPOCH + Duration::new(1_793_448_000, 500_000_000)
    );

    // Drained on the server and locally.
    assert!(client.poll().await.unwrap().is_empty());
    assert_eq!(client.stats().malformed, 0);
}

#[tokio::test]
async fn filtered_interactions_keep_the_rest_buffered() {
    let mock = Mock::start().await;
    let client = mock.backend().create().await.unwrap();
    let p1 = client.generate_payload(None, opts()).unwrap();
    let p2 = client.generate_payload(None, opts()).unwrap();
    mock.dns_hit(&p1, "A");
    mock.dns_hit(&p2, "TXT");
    let got = client
        .interactions(&InteractionFilter::by_payload_id(p1.id().clone()))
        .await
        .unwrap();
    assert_eq!(got.len(), 1);
    // p2's hit is buffered even though the server already handed it out.
    let rest = client.poll().await.unwrap();
    assert_eq!(rest.len(), 1);
    assert_eq!(rest[0].dns.as_ref().unwrap().qtype, DnsQueryType::Txt);
}

#[tokio::test]
async fn restore_after_restart_sees_offline_hits() {
    let mock = Mock::start().await;
    let (persisted, payload) = {
        let client = mock.backend().create().await.unwrap();
        let payload = client.generate_payload(Some("old"), opts()).unwrap();
        let state = client.state();
        let BackendState::Interactsh {
            server_url,
            rsa_private_key_pkcs8,
            ..
        } = &state.backend
        else {
            panic!("wrong backend state");
        };
        assert_eq!(server_url, &mock.url());
        assert!(!rsa_private_key_pkcs8.is_empty());
        (serde_json::to_string(&state).unwrap(), payload)
    }; // client dropped: hexe closed

    assert!(mock.http_hit(&payload)); // recorded while offline

    // "Restart": a fresh backend from the same config, state from disk.
    let state: ClientState = serde_json::from_str(&persisted).unwrap();
    let restored = mock.backend().restore(state.clone()).await.unwrap();
    assert_eq!(
        mock.lock().registrations.len(),
        1,
        "restore did network I/O"
    );
    assert_eq!(restored.state(), state);
    let got = restored.poll().await.unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].payload_id, *payload.id());
    assert_eq!(got[0].custom_data.as_deref(), Some("old"));

    // Through the trait object too, and new payloads stay in the partition.
    let dyn_client = mock.backend().restore_client(state).await.unwrap();
    let fresh = dyn_client.generate_payload(None, opts()).unwrap();
    assert_eq!(fresh.id().correlation(), payload.id().correlation());
}

#[tokio::test]
async fn server_restart_triggers_reregistration() {
    let mock = Mock::start().await;
    let client = mock.backend().create().await.unwrap();
    let p = client.generate_payload(None, opts()).unwrap();
    mock.restart();
    assert!(
        !mock.dns_hit(&p, "A"),
        "unknown correlation must be dropped"
    );
    assert!(client.poll().await.unwrap().is_empty());
    assert_eq!(client.stats().reregistrations, 1);
    assert_eq!(client.status(), BackendStatus::Ok);
    assert_eq!(mock.lock().registrations.len(), 2);
    assert!(mock.dns_hit(&p, "A"));
    assert_eq!(client.poll().await.unwrap().len(), 1);
}

#[tokio::test]
async fn restored_client_reregisters_with_a_restarted_server() {
    let mock = Mock::start().await;
    let client = mock.backend().create().await.unwrap();
    let p = client.generate_payload(None, opts()).unwrap();
    let state = client.state();
    drop(client);
    mock.restart();
    let restored = mock.backend().restore(state).await.unwrap();
    assert!(restored.poll().await.unwrap().is_empty());
    assert!(mock.dns_hit(&p, "A"));
    // The same RSA key / secret decrypts after re-registration.
    assert_eq!(restored.poll().await.unwrap().len(), 1);
}

#[tokio::test]
async fn unreachable_server() {
    // A port nothing listens on, and held for the whole test: bound but not
    // listening, so connecting is refused and no other test can get it.
    let held = tokio::net::TcpSocket::new_v4().unwrap();
    held.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let port = held.local_addr().unwrap().port();
    let backend = InteractshBackend::new(InteractshConfig {
        server_url: Some(format!("http://127.0.0.1:{port}")),
        connect_timeout: Duration::from_secs(1),
        request_timeout: Duration::from_secs(1),
        ..InteractshConfig::default()
    })
    .unwrap();
    assert!(matches!(
        backend.create_client().await,
        Err(OastError::Unreachable(_))
    ));

    // A live client whose server goes away keeps its buffer and reports status.
    let mut mock = Mock::start().await;
    let client = mock.backend().create().await.unwrap();
    let p1 = client.generate_payload(None, opts()).unwrap();
    let p2 = client.generate_payload(None, opts()).unwrap();
    mock.dns_hit(&p1, "A");
    mock.dns_hit(&p2, "A");
    let first = client
        .interactions(&InteractionFilter::by_payload_id(p1.id().clone()))
        .await
        .unwrap();
    assert_eq!(first.len(), 1);
    // Server gone: once its task has ended, the listener is closed.
    mock.task.abort();
    let _ = (&mut mock.task).await;
    let rest = client.poll().await.unwrap();
    assert_eq!(rest.len(), 1, "buffered interaction returned while offline");
    let since = match client.status() {
        BackendStatus::Unreachable { since, .. } => since,
        other => panic!("status {other:?}"),
    };
    assert!(client.poll().await.unwrap().is_empty());
    match client.status() {
        BackendStatus::Unreachable { since: s2, .. } => assert_eq!(s2, since),
        other => panic!("status {other:?}"),
    }
}

#[tokio::test]
async fn hanging_server_times_out_without_blocking() {
    let mock = Mock::start().await;
    let backend = InteractshBackend::new(InteractshConfig {
        request_timeout: Duration::from_millis(300),
        connect_timeout: Duration::from_millis(300),
        ..mock.config()
    })
    .unwrap();
    let client = backend.create().await.unwrap();
    mock.set_mode(Mode::Hang);
    let start = Instant::now();
    assert!(client.poll().await.unwrap().is_empty());
    // Under the 10 s / 20 s default timeouts, so the configured 300 ms is
    // what fired; the rest is slack for a loaded machine.
    assert!(
        start.elapsed() < Duration::from_secs(8),
        "{:?}",
        start.elapsed()
    );
    assert!(matches!(client.status(), BackendStatus::Unreachable { .. }));
    mock.set_mode(Mode::Normal);
    assert!(client.poll().await.unwrap().is_empty());
    assert_eq!(client.status(), BackendStatus::Ok);
}

#[tokio::test]
async fn auth_token_header() {
    let mock = Mock::start_with_token(Some("s3cret")).await;
    assert!(matches!(
        mock.backend().create().await,
        Err(OastError::Unauthorized(_))
    ));
    let with_token = InteractshBackend::new(InteractshConfig {
        token: Some("s3cret".into()),
        ..mock.config()
    })
    .unwrap();
    let client = with_token.create().await.unwrap();
    let p = client.generate_payload(None, opts()).unwrap();
    mock.dns_hit(&p, "A");
    assert_eq!(client.poll().await.unwrap().len(), 1);
    client.deregister().await.unwrap();
    let authed: Vec<String> = mock
        .lock()
        .auth_seen
        .iter()
        .filter(|(_, a)| a.as_deref() == Some("s3cret"))
        .map(|(p, _)| p.clone())
        .collect();
    assert_eq!(authed, ["/register", "/poll", "/deregister"]);

    // A token revoked mid-session is a typed error and shows in the status.
    mock.lock().token = Some("rotated".into());
    assert!(matches!(
        client.poll().await,
        Err(OastError::Unauthorized(_))
    ));
    assert!(matches!(client.status(), BackendStatus::Unreachable { .. }));
}

#[tokio::test]
async fn registration_rejection_is_typed() {
    let mock = Mock::start().await;
    mock.lock().reject_register = Some((400, "invalid correlation-id length".into()));
    match mock.backend().create().await {
        Err(OastError::Protocol(m)) => assert!(m.contains("invalid correlation-id"), "{m}"),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn deregister_removes_the_client() {
    let mock = Mock::start().await;
    let client = mock.backend().create().await.unwrap();
    let p = client.generate_payload(None, opts()).unwrap();
    client.deregister().await.unwrap();
    assert_eq!(mock.lock().deregistrations, 1);
    assert!(!mock.dns_hit(&p, "A"));
    assert!(matches!(
        client.deregister().await,
        Err(OastError::Protocol(_))
    ));
}

#[tokio::test]
async fn state_mismatch() {
    let mock = Mock::start().await;
    let backend = mock.backend();
    let key = SecretKey::generate().unwrap();
    assert!(matches!(
        backend.restore(ClientState::new(key.clone())).await,
        Err(OastError::StateMismatch(_))
    ));
    let client = backend.create().await.unwrap();
    let mut state = client.state();
    if let BackendState::Interactsh { server_url, .. } = &mut state.backend {
        *server_url = "https://other.example".into();
    }
    assert!(matches!(
        backend.restore_client(state).await,
        Err(OastError::StateMismatch(_))
    ));
    // Equivalent spellings of the same server are accepted.
    let mut state = client.state();
    if let BackendState::Interactsh { server_url, .. } = &mut state.backend {
        *server_url = format!("HTTP://{}/", mock.addr);
    }
    assert!(backend.restore(state).await.is_ok());
    // A corrupt stored key is an error, not a panic.
    let mut state = client.state();
    if let BackendState::Interactsh {
        rsa_private_key_pkcs8,
        ..
    } = &mut state.backend
    {
        *rsa_private_key_pkcs8 = SecretBytes::new(vec![0x30, 0x03, 1, 2, 3]);
    }
    assert!(matches!(
        backend.restore(state).await,
        Err(OastError::InvalidSecretKey(_))
    ));
}

#[tokio::test]
async fn unsupported_protocols_are_counted() {
    let mock = Mock::start().await;
    let client = mock.backend().create().await.unwrap();
    let p = client.generate_payload(None, opts()).unwrap();
    assert!(mock.hit(
        &p.to_string(),
        json!({"protocol": "ldap", "raw-request": "bind", "remote-address": "192.0.2.1"})
    ));
    mock.dns_hit(&p, "A");
    let got = client.poll().await.unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(client.stats().unsupported, 1);
}

async fn poll_with_raw(
    mock: &Mock,
    client: &InteractshClient,
    raw: Vec<u8>,
) -> Result<usize, OastError> {
    mock.set_mode(Mode::Raw(raw));
    client.poll().await.map(|v| v.len())
}

fn ok_with_body(body: &[u8]) -> Vec<u8> {
    let mut out = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len()).into_bytes();
    out.extend_from_slice(body);
    out
}

#[tokio::test]
async fn malformed_and_oversized_responses_are_errors() {
    let mock = Mock::start().await;
    let client = mock.backend().create().await.unwrap();

    for body in [
        &b"not json"[..],
        br#"{"data":"x"}"#,
        br#"{"data":["AAAA"]}"#,
        br#"{"data":["AAAA"],"aes_key":"garbage"}"#,
        br#"{"data":["AAAA"],"aes_key":"QUFBQQ=="}"#,
    ] {
        assert!(
            matches!(
                poll_with_raw(&mock, &client, ok_with_body(body)).await,
                Err(OastError::Protocol(_))
            ),
            "{}",
            String::from_utf8_lossy(body)
        );
    }
    // Valid JSON, empty / null data: fine.
    for body in [
        &b"{}"[..],
        br#"{"data":null,"aes_key":null}"#,
        br#"{"data":[]}"#,
    ] {
        assert_eq!(
            poll_with_raw(&mock, &client, ok_with_body(body)).await,
            Ok(0)
        );
    }
    // Over 16 MiB.
    let mut huge = b"{\"data\":[\"".to_vec();
    huge.resize(17 << 20, b'A');
    huge.extend_from_slice(b"\"]}");
    assert!(matches!(
        poll_with_raw(&mock, &client, ok_with_body(&huge)).await,
        Err(OastError::Protocol(_))
    ));
    // Not HTTP at all, or cut off: an error or an unreachable status, never
    // a panic or a hang.
    for raw in [
        &b"\x00\x01garbage\r\n\r\n"[..],
        b"HTTP/1.1 200 OK\r\nContent-Length: 50\r\n\r\n{}",
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n",
        b"",
    ] {
        match poll_with_raw(&mock, &client, raw.to_vec()).await {
            Ok(0) => assert!(matches!(client.status(), BackendStatus::Unreachable { .. })),
            Ok(n) => panic!("{n} interactions from garbage"),
            Err(_) => {}
        }
    }
    // A 5xx is transient: status only.
    assert_eq!(
        poll_with_raw(
            &mock,
            &client,
            b"HTTP/1.1 503 Busy\r\nContent-Length: 0\r\n\r\n".to_vec()
        )
        .await,
        Ok(0)
    );
    assert!(matches!(client.status(), BackendStatus::Unreachable { .. }));
    mock.set_mode(Mode::Normal);
    assert_eq!(client.poll().await, Ok(Vec::new()));
    assert_eq!(client.status(), BackendStatus::Ok);
}

/// Arbitrary response bytes never panic the client (proptest over a live
/// socket).
#[test]
fn arbitrary_responses_never_panic() {
    use proptest::prelude::*;
    use proptest::test_runner::{Config, TestRunner};

    let rt = tokio::runtime::Runtime::new().unwrap();
    let (mock, client) = rt.block_on(async {
        let mock = Mock::start().await;
        let backend = InteractshBackend::new(InteractshConfig {
            request_timeout: Duration::from_millis(500),
            ..mock.config()
        })
        .unwrap();
        let client = backend.create().await.unwrap();
        (mock, client)
    });
    let strategy = prop_oneof![
        proptest::collection::vec(any::<u8>(), 0..300),
        proptest::collection::vec(any::<u8>(), 0..300).prop_map(|b| ok_with_body(&b)),
        "[ -~]{0,200}".prop_map(|s| ok_with_body(
            format!(r#"{{"data":["{s}"],"aes_key":"{s}"}}"#).as_bytes()
        )),
    ];
    let mut runner = TestRunner::new(Config {
        cases: 96,
        ..Config::default()
    });
    runner
        .run(&strategy, |raw| {
            let _ = rt.block_on(poll_with_raw(&mock, &client, raw));
            Ok(())
        })
        .unwrap();
    rt.block_on(async {
        mock.set_mode(Mode::Normal);
        assert_eq!(client.poll().await, Ok(Vec::new()));
    });
}
