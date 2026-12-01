//! Test support (feature `test-support`): an in-process mock interactsh
//! server that speaks the real protocol (RSA-OAEP-wrapped AES key,
//! AES-256-CTR entries) on loopback, for tests in this and other crates
//! (the TUI engine tests). No test contacts a public server.
//!
//! Supports `POST /register`, `GET /poll`, `POST /deregister` and an
//! optional `Authorization` token. `tests/oast_interactsh.rs` keeps its own
//! richer copy (failure modes, raw replies).
// Test scaffolding: a broken mock should fail loudly.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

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

use super::interactsh::{InteractshBackend, InteractshConfig};
use super::Payload;

/// The payload domain the mock serves.
pub const MOCK_DOMAIN: &str = "oast.test";

struct Registered {
    secret: String,
    aes: [u8; 32],
    wrapped: String,
    pending: Vec<Value>,
}

#[derive(Default)]
struct State {
    clients: HashMap<String, Registered>,
    token: Option<String>,
    registrations: usize,
    deregistrations: usize,
    polls: usize,
}

/// A running mock interactsh server; stops when dropped.
#[derive(Debug)]
pub struct MockInteractsh {
    addr: SocketAddr,
    state: Arc<Mutex<State>>,
    task: JoinHandle<()>,
}

impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("State")
            .field("clients", &self.clients.len())
            .finish_non_exhaustive()
    }
}

impl MockInteractsh {
    /// Starts a mock on an ephemeral loopback port; `token` makes it require
    /// that `Authorization` header.
    pub async fn start(token: Option<&str>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let state = Arc::new(Mutex::new(State {
            token: token.map(str::to_owned),
            ..State::default()
        }));
        let shared = Arc::clone(&state);
        let task = tokio::spawn(async move {
            while let Ok((sock, _)) = listener.accept().await {
                let st = Arc::clone(&shared);
                tokio::spawn(async move {
                    let _ = serve(sock, st).await;
                });
            }
        });
        Self { addr, state, task }
    }

    /// `http://127.0.0.1:<port>`.
    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// A backend config pointing at the mock (payloads under [`MOCK_DOMAIN`]).
    pub fn config(&self) -> InteractshConfig {
        InteractshConfig {
            server_url: Some(self.url()),
            payload_domain: Some(MOCK_DOMAIN.into()),
            connect_timeout: Duration::from_secs(2),
            request_timeout: Duration::from_secs(3),
            ..InteractshConfig::default()
        }
    }

    /// A backend for [`Self::config`].
    pub fn backend(&self) -> InteractshBackend {
        InteractshBackend::new(self.config()).unwrap()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    /// Registered clients now.
    pub fn clients(&self) -> usize {
        self.lock().clients.len()
    }

    /// Successful registrations so far.
    pub fn registrations(&self) -> usize {
        self.lock().registrations
    }

    /// Successful deregistrations so far.
    pub fn deregistrations(&self) -> usize {
        self.lock().deregistrations
    }

    /// Poll requests so far.
    pub fn polls(&self) -> usize {
        self.lock().polls
    }

    /// Server restart: all registrations are forgotten.
    pub fn restart(&self) {
        self.lock().clients.clear();
    }

    /// Records a hit on `host` as interactsh does: a label that is exactly
    /// a 33-char id whose correlation part is an xid of a registered
    /// client. False if nobody registered for it.
    pub fn hit(&self, host: &str, mut interaction: Value) -> bool {
        let host = host.to_ascii_lowercase();
        let labels: Vec<&str> = host.split('.').collect();
        let mut st = self.lock();
        for (i, label) in labels.iter().enumerate() {
            if label.len() != 33 {
                continue;
            }
            for start in 0..=label.len() - 33 {
                let chunk = &label[start..start + 33];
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

    /// A DNS lookup of the payload host with query type `qtype`.
    pub fn dns_hit(&self, payload: &Payload, qtype: &str) -> bool {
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

    /// An HTTP request to `http://<payload>/ssrf?x=1`.
    pub fn http_hit(&self, payload: &Payload) -> bool {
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

impl Drop for MockInteractsh {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn reply(status: u16, body: &Value) -> Vec<u8> {
    let body = body.to_string();
    format!(
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

/// What `rs/xid` `FromString` accepts: 20 chars of `0-9a-v`, the last one
/// `0` or `g`.
fn is_xid(s: &str) -> bool {
    const ENC: &[u8] = b"0123456789abcdefghijklmnopqrstuv";
    s.len() == 20
        && s.bytes().all(|c| ENC.contains(&c))
        && matches!(s.as_bytes().last(), Some(b'0' | b'g'))
}

/// AES-256-CTR as interactsh's server does it (the IV is the first counter
/// block, incremented big-endian across all 16 bytes).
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
    let out = handle(&state, &method, &target, auth, &body);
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
    if let Some(token) = &st.token {
        if auth.as_deref() != Some(token.as_str()) {
            return reply(401, &json!({"error": "unauthorized"}));
        }
    }
    match (method, path) {
        ("POST", "/register") => {
            let Ok(req) = serde_json::from_slice::<Value>(body) else {
                return reply(400, &json!({"error": "could not decode json body"}));
            };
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
            let public = RsaPublicKey::from_public_key_der(pem.contents()).unwrap();
            let mut aes = [0u8; 32];
            OsRng.fill_bytes(&mut aes);
            let wrapped = STANDARD.encode(
                public
                    .encrypt(&mut OsRng, Oaep::new::<rsa::sha2::Sha256>(), &aes)
                    .unwrap(),
            );
            st.registrations += 1;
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
            st.polls += 1;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oast::{InteractionKind, OastClient, PayloadOptions};

    #[tokio::test]
    async fn mock_round_trip() {
        let mock = MockInteractsh::start(Some("tok")).await;
        let backend = InteractshBackend::new(InteractshConfig {
            token: Some("tok".into()),
            ..mock.config()
        })
        .unwrap();
        let client = backend.create().await.unwrap();
        let p = client
            .generate_payload(None, PayloadOptions::default())
            .unwrap();
        assert!(mock.dns_hit(&p, "A"));
        assert!(mock.http_hit(&p));
        let got = client.poll().await.unwrap();
        assert_eq!(
            got.iter().map(|i| i.kind).collect::<Vec<_>>(),
            [InteractionKind::Dns, InteractionKind::Http]
        );
        OastClient::deregister(&client).await.unwrap();
        assert_eq!((mock.registrations(), mock.deregistrations()), (1, 1));
        assert_eq!(mock.clients(), 0);
    }
}
