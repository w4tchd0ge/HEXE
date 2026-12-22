//! End to end on loopback: a real `hexe-oracle` (DNS over UDP and TCP, HTTP,
//! HTTPS, SMTP with STARTTLS, SMTPS, the polling API behind a certificate
//! from a test CA and an access token) polled by hexe-core's `hexe-oracle`
//! client, and a scanner run whose local target calls the planted payload
//! back, so the `callback` matcher fires on interactions the server saw.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, Issuer, KeyPair, SanType};
use rustls_pki_types::{CertificateDer, ServerName};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio_util::sync::CancellationToken;

use hexe_core::http::HttpMessage;
use hexe_core::insertion::Context;
use hexe_core::net::{Client, ClientConfig, Scheme, Target};
use hexe_core::oast::hexe_oracle::{HexeOracleBackend, HexeOracleClient, HexeOracleConfig};
use hexe_core::oast::{
    Interaction, InteractionKind, OastClient, OastError, Payload, PayloadOptions, SecretKey,
    SmtpProtocol,
};
use hexe_core::scanner::{Check, ClientProbe, InsertionTarget, NoFileResolver, ScanRunner};
use hexe_core::scope::{Scope, ScopeRule, SharedScope};
use hexe_core::send::SendEngine;

const DOMAIN: &str = "oast.test";
const TOKEN: &str = "e2e-access-token";

struct Pki {
    ca: CertificateDer<'static>,
    leaf_pem: String,
    key_pem: String,
}

fn pki() -> Pki {
    let ca_key = KeyPair::generate().unwrap();
    let mut ca = CertificateParams::new(Vec::<String>::new()).unwrap();
    ca.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    ca.distinguished_name
        .push(DnType::CommonName, "hexe-oracle test CA");
    let ca_cert = ca.self_signed(&ca_key).unwrap();
    let issuer = Issuer::new(ca, ca_key);
    let mut leaf = CertificateParams::new(vec![DOMAIN.to_owned(), format!("*.{DOMAIN}")]).unwrap();
    leaf.subject_alt_names
        .push(SanType::IpAddress("127.0.0.1".parse().unwrap()));
    let leaf_key = KeyPair::generate().unwrap();
    let leaf_cert = leaf.signed_by(&leaf_key, &issuer).unwrap();
    Pki {
        ca: ca_cert.der().clone(),
        leaf_pem: leaf_cert.pem(),
        key_pem: leaf_key.serialize_pem(),
    }
}

struct Harness {
    _dir: tempfile::TempDir,
    pki: Pki,
    running: hexe_oracle::Running,
}

impl Harness {
    fn bound(&self) -> hexe_oracle::Bound {
        self.running.bound
    }

    fn api_url(&self) -> String {
        format!("https://{}", self.bound().https.unwrap())
    }

    fn backend(&self, token: Option<&str>) -> HexeOracleBackend {
        HexeOracleBackend::new(HexeOracleConfig {
            server_url: Some(self.api_url()),
            token: token.map(str::to_owned),
            payload_domain: Some(DOMAIN.into()),
            connect_timeout: Duration::from_secs(5),
            request_timeout: Duration::from_secs(5),
            accept_invalid_certs: false,
            extra_roots: vec![self.pki.ca.clone()],
        })
        .unwrap()
    }
}

async fn start() -> Harness {
    start_with("").await
}

/// [`start`] with extra `[limits]` lines.
async fn start_with(limits: &str) -> Harness {
    let dir = tempfile::tempdir().unwrap();
    let pki = pki();
    let cert = dir.path().join("fullchain.pem");
    let key = dir.path().join("privkey.pem");
    let token = dir.path().join("token");
    std::fs::write(&cert, &pki.leaf_pem).unwrap();
    std::fs::write(&key, &pki.key_pem).unwrap();
    std::fs::write(&token, format!("{TOKEN}\n")).unwrap();
    let state = dir.path().join("state");
    let text = format!(
        r#"
domain = "{DOMAIN}"
public_ipv4 = "127.0.0.1"
state_dir = {state:?}
api_token_file = {token:?}
[listen]
dns = "127.0.0.1:0"
http = "127.0.0.1:0"
https = "127.0.0.1:0"
smtp = "127.0.0.1:0"
smtps = "127.0.0.1:0"
[tls]
cert = {cert:?}
key = {key:?}
[limits]
idle_timeout_secs = 5
{limits}
"#,
        state = state.display().to_string(),
        token = token.display().to_string(),
        cert = cert.display().to_string(),
        key = key.display().to_string(),
    );
    let path = dir.path().join("config.toml");
    std::fs::write(&path, text).unwrap();
    let config = hexe_oracle::Config::load(&path).unwrap();
    // Port 0 for DNS: TCP binds UDP's port; retry on the rare collision.
    let mut last = None;
    for _ in 0..5 {
        match hexe_oracle::start(config.clone()).await {
            Ok(running) => {
                return Harness {
                    _dir: dir,
                    pki,
                    running,
                }
            }
            Err(e) => last = Some(e),
        }
    }
    panic!("server did not start: {last:?}");
}

fn dns_query(name: &str, qtype: u16, id: u16) -> Vec<u8> {
    let mut p = id.to_be_bytes().to_vec();
    p.extend([0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0]);
    for l in name.split('.') {
        p.push(l.len() as u8);
        p.extend_from_slice(l.as_bytes());
    }
    p.push(0);
    p.extend(qtype.to_be_bytes());
    p.extend(1u16.to_be_bytes());
    p
}

async fn udp_lookup(server: SocketAddr, name: &str, qtype: u16) -> Vec<u8> {
    let sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    sock.send_to(&dns_query(name, qtype, 0x4242), server)
        .await
        .unwrap();
    let mut buf = [0u8; 600];
    let (n, _) = tokio::time::timeout(Duration::from_secs(5), sock.recv_from(&mut buf))
        .await
        .unwrap()
        .unwrap();
    buf[..n].to_vec()
}

async fn tcp_lookup(server: SocketAddr, name: &str, qtype: u16) -> Vec<u8> {
    let mut s = TcpStream::connect(server).await.unwrap();
    let q = dns_query(name, qtype, 7);
    let mut framed = (q.len() as u16).to_be_bytes().to_vec();
    framed.extend(q);
    s.write_all(&framed).await.unwrap();
    let mut len = [0u8; 2];
    s.read_exact(&mut len).await.unwrap();
    let mut reply = vec![0u8; usize::from(u16::from_be_bytes(len))];
    s.read_exact(&mut reply).await.unwrap();
    reply
}

async fn http_hit(server: SocketAddr, host: &str, path: &str) -> String {
    let mut s = TcpStream::connect(server).await.unwrap();
    let req = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: e2e\r\n\r\n");
    s.write_all(req.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), s.read_to_end(&mut out)).await;
    String::from_utf8_lossy(&out).into_owned()
}

async fn smtp_say<S>(r: &mut BufReader<S>, line: &str) -> String
where
    S: tokio::io::AsyncRead + AsyncWrite + Unpin,
{
    if !line.is_empty() {
        r.get_mut()
            .write_all(format!("{line}\r\n").as_bytes())
            .await
            .unwrap();
    }
    // Read a full (possibly multi-line) reply.
    let mut all = String::new();
    loop {
        let mut l = String::new();
        let n = tokio::time::timeout(Duration::from_secs(5), r.read_line(&mut l))
            .await
            .unwrap()
            .unwrap();
        all.push_str(&l);
        if n == 0 || l.as_bytes().get(3) != Some(&b'-') {
            return all;
        }
    }
}

async fn smtp_mail<S>(r: &mut BufReader<S>, rcpt: &str)
where
    S: tokio::io::AsyncRead + AsyncWrite + Unpin,
{
    assert!(smtp_say(r, "MAIL FROM:<probe@example.org>")
        .await
        .starts_with("250"));
    assert!(smtp_say(r, &format!("RCPT TO:<{rcpt}>"))
        .await
        .starts_with("250"));
    assert!(smtp_say(r, "DATA").await.starts_with("354"));
    assert!(smtp_say(r, "Subject: e2e\r\n\r\nhello\r\n.")
        .await
        .starts_with("250"));
    assert!(smtp_say(r, "QUIT").await.starts_with("221"));
}

fn tls_connector(ca: &CertificateDer<'static>) -> tokio_rustls::TlsConnector {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(ca.clone()).unwrap();
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_root_certificates(roots)
    .with_no_client_auth();
    tokio_rustls::TlsConnector::from(Arc::new(config))
}

async fn poll_until(client: &HexeOracleClient, want: usize) -> Vec<Interaction> {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut got = Vec::new();
    while got.len() < want && Instant::now() < deadline {
        got.extend(client.poll().await.unwrap());
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    got
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dns_http_smtp_hits_reach_the_core_client() {
    let h = start().await;
    let b = h.bound();
    let backend = h.backend(Some(TOKEN));
    let client = backend.create().await.unwrap();

    // The server and the client derive one correlation id from one key.
    let key = client.secret_key().as_bytes();
    assert_eq!(
        hexe_oracle::correlate::correlation_id(key),
        client.secret_key().correlation_id().as_str()
    );

    let p = client
        .generate_payload(Some("e2e"), PayloadOptions::default())
        .unwrap();
    let host = p.to_string();
    assert!(host.ends_with(".oast.test"), "{host}");
    // QA-3066: minted under the payload domain while the API (registered
    // and polled below) is reached at another name and port.
    assert!(backend.server_url().starts_with("https://127.0.0.1:"));
    assert!(!host.contains("127.0.0.1"), "{host}");

    // DNS over UDP: an authoritative A answer pointing at the server.
    let reply = udp_lookup(b.dns_udp.unwrap(), &host, 1).await;
    assert_eq!(&reply[..2], &[0x42, 0x42]);
    assert_eq!(reply[3] & 0x0f, 0, "NOERROR");
    assert!(reply[2] & 0x04 != 0, "authoritative");
    assert_eq!(&reply[reply.len() - 4..], &[127, 0, 0, 1]);
    // DNS over TCP, MX type.
    let reply = tcp_lookup(b.dns_tcp.unwrap(), &host, 15).await;
    assert_eq!(u16::from_be_bytes([reply[6], reply[7]]), 1, "one MX answer");
    // Outside the zone: refused, not recorded.
    let reply = udp_lookup(b.dns_udp.unwrap(), "example.org", 1).await;
    assert_eq!(reply[3] & 0x0f, 5);

    // HTTP: the full request is captured.
    let answer = http_hit(b.http.unwrap(), &host, "/ssrf?x=1").await;
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");

    // SMTP in clear, then with STARTTLS, then SMTPS.
    let rcpt = format!("probe@{host}");
    let mut r = BufReader::new(TcpStream::connect(b.smtp.unwrap()).await.unwrap());
    assert!(smtp_say(&mut r, "").await.starts_with("220"));
    assert!(smtp_say(&mut r, "EHLO e2e").await.contains("STARTTLS"));
    smtp_mail(&mut r, &rcpt).await;

    let mut r = BufReader::new(TcpStream::connect(b.smtp.unwrap()).await.unwrap());
    smtp_say(&mut r, "").await;
    smtp_say(&mut r, "EHLO e2e").await;
    assert!(smtp_say(&mut r, "STARTTLS").await.starts_with("220"));
    let plain = r.into_inner();
    let tls = tls_connector(&h.pki.ca)
        .connect(ServerName::try_from(DOMAIN).unwrap(), plain)
        .await
        .unwrap();
    let mut r = BufReader::new(tls);
    let ehlo = smtp_say(&mut r, "EHLO e2e").await;
    assert!(!ehlo.contains("STARTTLS"), "{ehlo}");
    smtp_mail(&mut r, &rcpt).await;

    let tls = tls_connector(&h.pki.ca)
        .connect(
            ServerName::try_from(DOMAIN).unwrap(),
            TcpStream::connect(b.smtps.unwrap()).await.unwrap(),
        )
        .await
        .unwrap();
    let mut r = BufReader::new(tls);
    assert!(smtp_say(&mut r, "").await.starts_with("220"));
    smtp_say(&mut r, "EHLO e2e").await;
    smtp_mail(&mut r, &rcpt).await;

    // A payload of another key is never recorded for us.
    let stranger = SecretKey::generate().unwrap().correlation_id();
    http_hit(
        b.http.unwrap(),
        &format!("{stranger}abcdefghijklm.oast.test"),
        "/",
    )
    .await;

    let got = poll_until(&client, 6).await;
    let kinds = |k| got.iter().filter(|i| i.kind == k).count();
    assert_eq!(kinds(InteractionKind::Dns), 2, "{got:#?}");
    assert_eq!(kinds(InteractionKind::Http), 1);
    assert_eq!(kinds(InteractionKind::Smtp), 3);
    for i in &got {
        assert_eq!(&i.payload_id, p.id());
        assert_eq!(i.custom_data.as_deref(), Some("e2e"));
        assert!(i.client_ip.is_loopback());
    }
    let http = got
        .iter()
        .find(|i| i.kind == InteractionKind::Http)
        .unwrap();
    let raw = http.http.as_ref().unwrap().request.as_bytes();
    assert!(raw.starts_with(b"GET /ssrf?x=1 HTTP/1.1\r\n"));
    assert!(http.http.as_ref().unwrap().response.is_some());
    let smtps: Vec<_> = got.iter().filter_map(|i| i.smtp.as_ref()).collect();
    assert!(smtps
        .iter()
        .any(|s| s.conversation.contains("-- TLS established --")));
    assert!(smtps.iter().any(|s| s.protocol == SmtpProtocol::Smtps));
    assert!(smtps
        .iter()
        .all(|s| s.conversation.contains("RCPT TO:<probe@")));

    // Polls acknowledge: nothing is delivered twice.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(client.poll().await.unwrap().is_empty());
    assert_eq!(client.stats().foreign, 0);

    h.running.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_api_refuses_what_it_must() {
    let h = start().await;
    // No access token: registration is refused.
    let err = h.backend(None).create().await.unwrap_err();
    assert!(matches!(err, OastError::Unauthorized(_)), "{err:?}");
    let err = h.backend(Some("wrong")).create().await.unwrap_err();
    assert!(matches!(err, OastError::Unauthorized(_)), "{err:?}");

    // Over cleartext HTTP the API is refused (the key would cross in clear).
    let api = format!("http://{}", h.bound().http.unwrap());
    let backend = HexeOracleBackend::new(HexeOracleConfig {
        server_url: Some(api),
        token: Some(TOKEN.into()),
        payload_domain: Some(DOMAIN.into()),
        ..HexeOracleConfig::default()
    })
    .unwrap();
    let err = backend.create().await.unwrap_err();
    assert!(matches!(err, OastError::Config(_)), "{err:?}");

    // A forgotten client re-registers on its next poll and keeps its id.
    let backend = h.backend(Some(TOKEN));
    let client = backend.create().await.unwrap();
    client.deregister().await.unwrap();
    assert!(client.poll().await.unwrap().is_empty());
    assert_eq!(client.stats().reregistrations, 1);

    // A restored client (same key) sees hits recorded while it was away.
    let p = client
        .generate_payload(None, PayloadOptions::default())
        .unwrap();
    let state = client.state();
    drop(client);
    http_hit(h.bound().http.unwrap(), &p.to_string(), "/later").await;
    let restored = backend.restore(state).await.unwrap();
    let got = poll_until(&restored, 1).await;
    assert_eq!(got.len(), 1);
    assert_eq!(&got[0].payload_id, p.id());

    // Hostile bytes on every port never take the server down.
    let b = h.bound();
    for addr in [b.http, b.smtp, b.dns_tcp].into_iter().flatten() {
        let mut s = TcpStream::connect(addr).await.unwrap();
        let _ = s.write_all(&[0xffu8; 70_000]).await;
        let _ = s.write_all(b"\x00\r\n\r\n\x16\x03\x01").await;
        drop(s);
    }
    let sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    for junk in [&b"\x00"[..], &[0xffu8; 512][..], &[0u8; 12][..]] {
        sock.send_to(junk, b.dns_udp.unwrap()).await.unwrap();
    }
    let reply = udp_lookup(b.dns_udp.unwrap(), "oast.test", 6).await;
    assert_eq!(reply[3] & 0x0f, 0, "still answering");
    h.running.shutdown().await;
}

/// A target with a blind server-side fetch: it resolves the host it is
/// given in `?url=` (against the Oracle's DNS) and fetches it (from the
/// Oracle's HTTP port), the way a vulnerable URL preview would.
async fn fetching_target(dns: SocketAddr, http: SocketAddr) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut tmp).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(&tmp[..n]),
                    }
                }
                let line = String::from_utf8_lossy(&buf)
                    .lines()
                    .next()
                    .unwrap_or("")
                    .to_owned();
                let url = line
                    .split_once("url=")
                    .map(|(_, rest)| rest.split(' ').next().unwrap_or(""))
                    .unwrap_or("");
                let host = url
                    .trim_start_matches("http://")
                    .split('/')
                    .next()
                    .unwrap_or("")
                    .to_owned();
                if host.ends_with(DOMAIN) {
                    udp_lookup(dns, &host, 1).await;
                    http_hit(http, &host, "/preview").await;
                }
                let _ = s
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    )
                    .await;
            });
        }
    });
    addr
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_scan_confirms_a_blind_fetch_through_the_server() {
    let h = start().await;
    let b = h.bound();
    let client = h.backend(Some(TOKEN)).create().await.unwrap();
    let client: Arc<dyn OastClient> = Arc::new(client);
    let probe = Arc::new(ClientProbe::new(client));
    let target_addr = fetching_target(b.dns_udp.unwrap(), b.http.unwrap()).await;

    let src = hexe_core::scanner::builtin_check_files()
        .iter()
        .find(|(n, _)| *n == "oob-interaction-probe.toml")
        .unwrap()
        .1
        .replace("oast_wait_secs = 10", "oast_wait_secs = 5");
    let check = Check::from_toml(src.as_bytes(), &NoFileResolver).unwrap();
    let insertion = InsertionTarget::template(
        Target::new(Scheme::Http, "127.0.0.1", target_addr.port()),
        HttpMessage::request(
            b"GET /preview?url={{payload.transformed}} HTTP/1.1\r\nHost: shop.test\r\n\r\n"
                .to_vec(),
        ),
    )
    .with_context(Context::ParamValue);
    let scope = SharedScope::new(Scope::new().include(ScopeRule::host("127.0.0.1").unwrap()));
    let runner = ScanRunner::new(SendEngine::new(
        Client::new(ClientConfig::default()).unwrap(),
    ))
    .with_scope(scope)
    .with_oast(probe);
    let report = runner
        .run(&check, &insertion, "e2e", &CancellationToken::new())
        .await
        .unwrap();
    let issue = report.issue().expect("the callback matcher fired");
    assert_eq!(issue.check_id, "oob-interaction");
    let kinds: Vec<InteractionKind> = issue.oast.iter().map(|e| e.kind).collect();
    assert!(kinds.contains(&InteractionKind::Dns), "{kinds:?}");
    assert!(kinds.contains(&InteractionKind::Http), "{kinds:?}");
    assert!(issue.hit.set_summary.is_some());
    let planted = String::from_utf8_lossy(&issue.payload.raw).into_owned();
    let (id, _) = Payload::parse_any(&planted).unwrap();
    assert!(issue.oast.iter().all(|e| e.payload_id == id));
    h.running.shutdown().await;
}

/// A UDP lookup that may get no answer.
async fn udp_try(sock: &UdpSocket, server: SocketAddr, name: &str, id: u16) -> Option<Vec<u8>> {
    sock.send_to(&dns_query(name, 1, id), server).await.unwrap();
    let mut buf = [0u8; 600];
    match tokio::time::timeout(Duration::from_millis(500), sock.recv_from(&mut buf)).await {
        Ok(Ok((n, _))) => Some(buf[..n].to_vec()),
        _ => None,
    }
}

// Regression (K3 review): UDP answers had no per-source rate limit, so the
// server reflected (and amplified up to ~17x) at whatever rate a spoofer
// sent. Over the limit a source gets a truncated empty answer for every
// other query and nothing for the rest; the hit still arrives over TCP.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dns_over_the_rate_limit_slips_and_tcp_still_records() {
    let h = start_with("dns_per_sec_per_ip = 0.0\ndns_burst_per_ip = 1.0").await;
    let b = h.bound();
    let client = h.backend(Some(TOKEN)).create().await.unwrap();
    let host = client
        .generate_payload(None, PayloadOptions::default())
        .unwrap()
        .to_string();
    let udp = b.dns_udp.unwrap();
    let sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let full = udp_try(&sock, udp, "oast.test", 1).await.unwrap();
    assert_eq!(u16::from_be_bytes([full[6], full[7]]), 1, "one A answer");
    let q = dns_query(&host, 1, 2);
    let slip = udp_try(&sock, udp, &host, 2).await.expect("a slip");
    assert!(slip[2] & 0x02 != 0, "TC set");
    assert_eq!(u16::from_be_bytes([slip[6], slip[7]]), 0, "no answers");
    assert!(slip.len() <= q.len(), "never larger than the query");
    assert!(
        udp_try(&sock, udp, &host, 3).await.is_none(),
        "then nothing"
    );

    // The resolver's TCP retry is answered and recorded.
    let reply = tcp_lookup(b.dns_tcp.unwrap(), &host, 1).await;
    assert_eq!(u16::from_be_bytes([reply[6], reply[7]]), 1);
    let got = poll_until(&client, 1).await;
    assert_eq!(got.len(), 1, "only the TCP query is recorded: {got:#?}");
    h.running.shutdown().await;
}

async fn http_post(server: SocketAddr, host: &str, body_len: usize) {
    let mut s = TcpStream::connect(server).await.unwrap();
    let head = format!("POST /big HTTP/1.1\r\nHost: {host}\r\nContent-Length: {body_len}\r\n\r\n");
    s.write_all(head.as_bytes()).await.unwrap();
    s.write_all(&vec![b'x'; body_len]).await.unwrap();
    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), s.read_to_end(&mut out)).await;
}

// Regression (K3 review): one poll answer could hold 500 hits of 1 MiB
// each. Anyone who saw a payload could send a dozen large requests to it
// and every later poll overran the client's 16 MiB cap, so nothing was
// ever acknowledged or shown again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn large_hits_on_a_payload_never_wedge_the_client() {
    let h = start().await;
    let b = h.bound();
    let client = h.backend(Some(TOKEN)).create().await.unwrap();
    let host = client
        .generate_payload(None, PayloadOptions::default())
        .unwrap()
        .to_string();
    for _ in 0..14 {
        http_post(b.http.unwrap(), &host, 1 << 20).await;
    }
    let got = poll_until(&client, 14).await;
    assert_eq!(got.len(), 14);
    assert!(got
        .iter()
        .all(|i| i.http.as_ref().unwrap().request.as_bytes().len() == 1 << 20));
    h.running.shutdown().await;
}

// Regression (K3 review): the listener's outer timeout equalled the SMTP
// session limit, so a session still talking at the limit was cancelled
// before it was recorded.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_smtp_session_cut_at_the_time_limit_is_still_recorded() {
    let h = start_with("session_timeout_secs = 2").await;
    let client = h.backend(Some(TOKEN)).create().await.unwrap();
    let host = client
        .generate_payload(None, PayloadOptions::default())
        .unwrap()
        .to_string();
    let mut r = BufReader::new(TcpStream::connect(h.bound().smtp.unwrap()).await.unwrap());
    smtp_say(&mut r, "").await;
    smtp_say(&mut r, "EHLO e2e").await;
    smtp_say(&mut r, "MAIL FROM:<a@example.org>").await;
    smtp_say(&mut r, &format!("RCPT TO:<x@{host}>")).await;
    let mut last = String::new();
    for _ in 0..12 {
        last = smtp_say(&mut r, "NOOP").await;
        if last.starts_with("421") || last.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    // The server ended it: `421` when the limit fell between commands, a
    // close when it fell while waiting for one.
    assert!(last.starts_with("421") || last.is_empty(), "{last:?}");
    let got = poll_until(&client, 1).await;
    assert_eq!(got.len(), 1, "the session was recorded");
    let smtp = got[0].smtp.as_ref().unwrap();
    assert!(smtp.conversation.contains("C: NOOP"));
    h.running.shutdown().await;
}

// STARTTLS command injection (RFC 3207 §5, CVE-2011-0411 class): commands
// pipelined in plaintext behind STARTTLS must never run inside TLS.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plaintext_pipelined_after_starttls_is_discarded() {
    let h = start().await;
    let client = h.backend(Some(TOKEN)).create().await.unwrap();
    let host = client
        .generate_payload(None, PayloadOptions::default())
        .unwrap()
        .to_string();
    let mut r = BufReader::new(TcpStream::connect(h.bound().smtp.unwrap()).await.unwrap());
    smtp_say(&mut r, "").await;
    smtp_say(&mut r, "EHLO e2e").await;
    let reply = smtp_say(&mut r, "STARTTLS\r\nMAIL FROM:<injected@example.org>").await;
    assert!(reply.starts_with("220"), "{reply}");
    let tls = tls_connector(&h.pki.ca)
        .connect(ServerName::try_from(DOMAIN).unwrap(), r.into_inner())
        .await
        .unwrap();
    let mut r = BufReader::new(tls);
    smtp_say(&mut r, "EHLO e2e").await;
    // Had the injected MAIL run, this would be a second MAIL (still 250)
    // but the transcript would show it; RCPT before MAIL must be refused.
    assert!(smtp_say(&mut r, &format!("RCPT TO:<x@{host}>"))
        .await
        .starts_with("503"));
    smtp_mail(&mut r, &format!("x@{host}")).await;
    let got = poll_until(&client, 1).await;
    let smtp = got[0].smtp.as_ref().unwrap();
    assert!(
        smtp.conversation
            .contains("-- discarded plaintext pipelined after STARTTLS --"),
        "{}",
        smtp.conversation
    );
    assert!(
        !smtp.conversation.contains("injected@"),
        "{}",
        smtp.conversation
    );
    h.running.shutdown().await;
}
