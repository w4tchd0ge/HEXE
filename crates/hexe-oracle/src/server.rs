//! Listeners and the shared state; [`start`] binds everything the config
//! asks for and returns the bound addresses (port `0` picks a free port, so
//! tests run the whole server on loopback).

use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use ring::rand::{SecureRandom, SystemRandom};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::task::JoinSet;
use tokio_rustls::TlsAcceptor;

use crate::config::{Config, CustomResponses};
use crate::dns;
use crate::http;
use crate::ratelimit::{ConnLimiter, RateLimiter};
use crate::responses::Responses;
use crate::smtp::{self, TlsState};
use crate::store::{Details, Hit, Store};
use crate::{correlate, tls};

/// Largest acme TXT file read.
const MAX_ACME_FILE: u64 = 4096;
/// Most DNS queries served on one TCP connection.
const MAX_TCP_QUERIES: usize = 64;
/// Recorded DNS packets are cut to this size.
const MAX_DNS_RECORD: usize = 4096;
/// Concurrent UDP queries being answered.
const MAX_UDP_INFLIGHT: usize = 256;
/// How long past `session_timeout_secs` a TCP handler may run to finish
/// (write its last reply, record the session).
pub const SESSION_GRACE: Duration = Duration::from_secs(5);
/// Pause after a failed `accept` (descriptor exhaustion).
const ACCEPT_BACKOFF: Duration = Duration::from_millis(50);

/// State every connection handler reads.
pub struct Shared {
    /// The configuration.
    pub config: Config,
    /// Registrations and interactions.
    pub store: Store,
    /// Custom responses, when clients may set them.
    pub responses: Option<Responses>,
    /// Recorded hits per source address.
    pub hit_limit: RateLimiter,
    /// API calls per source address.
    pub api_limit: RateLimiter,
    /// Full DNS answers over UDP per source address.
    pub dns_limit: RateLimiter,
    /// Queries over the DNS limit so far (every other one gets a slip).
    dns_over: AtomicU64,
    /// The TLS acceptor, when a certificate is configured.
    pub tls: Option<TlsAcceptor>,
}

impl std::fmt::Debug for Shared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Shared")
            .field("config", &self.config)
            .field("store", &self.store.stats())
            .field("tls", &self.tls.is_some())
            .finish_non_exhaustive()
    }
}

/// Why the server could not start.
#[derive(Debug, thiserror::Error)]
pub enum StartError {
    /// A listener could not bind.
    #[error("cannot listen on {addr} ({service}): {source}")]
    Bind {
        /// The service.
        service: &'static str,
        /// The address.
        addr: SocketAddr,
        /// Why.
        source: std::io::Error,
    },
    /// The certificate is unusable.
    #[error("tls: {0}")]
    Tls(#[from] tls::TlsError),
    /// The state directory is unusable.
    #[error("state directory: {0}")]
    State(std::io::Error),
    /// The system RNG failed.
    #[error("system random number generator failed")]
    Rng,
}

/// The addresses the server actually bound.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Bound {
    /// DNS over UDP.
    pub dns_udp: Option<SocketAddr>,
    /// DNS over TCP.
    pub dns_tcp: Option<SocketAddr>,
    /// HTTP.
    pub http: Option<SocketAddr>,
    /// HTTPS (+ API).
    pub https: Option<SocketAddr>,
    /// SMTP.
    pub smtp: Option<SocketAddr>,
    /// SMTPS.
    pub smtps: Option<SocketAddr>,
}

/// A running server; dropping it (or [`Running::shutdown`]) stops it.
#[derive(Debug)]
pub struct Running {
    /// Where it listens.
    pub bound: Bound,
    /// The shared state (tests inspect the store).
    pub shared: Arc<Shared>,
    tasks: JoinSet<()>,
}

impl Running {
    /// Stops every listener.
    pub async fn shutdown(mut self) {
        self.tasks.abort_all();
        while self.tasks.join_next().await.is_some() {}
    }

    /// Waits until a listener task ends (it only ends on a fatal error).
    pub async fn wait(&mut self) {
        let _ = self.tasks.join_next().await;
    }
}

fn boot_id() -> Result<String, StartError> {
    let mut b = [0u8; 6];
    SystemRandom::new()
        .fill(&mut b)
        .map_err(|_| StartError::Rng)?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// Binds and starts every configured service.
pub async fn start(config: Config) -> Result<Running, StartError> {
    if let Some(dir) = &config.state_dir {
        std::fs::create_dir_all(dir).map_err(StartError::State)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        }
    }
    let acceptor = match &config.tls {
        Some(files) => Some(tls::acceptor(&files.cert, &files.key)?),
        None => None,
    };
    start_with_tls(config, acceptor).await
}

/// [`start`] with a ready acceptor (tests build theirs from DER).
pub async fn start_with_tls(
    config: Config,
    acceptor: Option<TlsAcceptor>,
) -> Result<Running, StartError> {
    let store = Store::new(boot_id()?, config.store.clone(), config.state_dir.clone())
        .map_err(StartError::State)?;
    let responses = match config.responses {
        CustomResponses::On(limits) => Some(
            Responses::open(
                limits,
                config.api_token.as_deref(),
                config.state_dir.as_deref(),
                |client| store.is_registered(client),
            )
            .map_err(StartError::State)?,
        ),
        CustomResponses::SwitchedOff | CustomResponses::NoAccessToken => None,
    };
    let l = &config.limits;
    let shared = Arc::new(Shared {
        hit_limit: RateLimiter::new(l.hits_per_sec_per_ip, l.hit_burst_per_ip),
        api_limit: RateLimiter::new(l.api_per_sec_per_ip, l.api_burst_per_ip),
        dns_limit: RateLimiter::new(l.dns_per_sec_per_ip, l.dns_burst_per_ip),
        dns_over: AtomicU64::new(0),
        store,
        responses,
        tls: acceptor,
        config,
    });
    let mut tasks = JoinSet::new();
    let mut bound = Bound::default();
    let listen = shared.config.listen.clone();
    let bind_err = |service, addr| {
        move |source| StartError::Bind {
            service,
            addr,
            source,
        }
    };

    if let Some(addr) = listen.dns {
        let udp = UdpSocket::bind(addr)
            .await
            .map_err(bind_err("dns/udp", addr))?;
        let udp_addr = udp.local_addr().map_err(bind_err("dns/udp", addr))?;
        // TCP on the same port as UDP unless configured apart.
        let tcp_addr = listen.dns_tcp.unwrap_or(udp_addr);
        let tcp = TcpListener::bind(tcp_addr)
            .await
            .map_err(bind_err("dns/tcp", tcp_addr))?;
        bound.dns_udp = Some(udp_addr);
        bound.dns_tcp = tcp.local_addr().ok();
        tasks.spawn(dns_udp(shared.clone(), udp));
        tasks.spawn(dns_tcp(shared.clone(), tcp));
    }
    if let Some(addr) = listen.http {
        let l = TcpListener::bind(addr)
            .await
            .map_err(bind_err("http", addr))?;
        bound.http = l.local_addr().ok();
        tasks.spawn(accept_loop(shared.clone(), l, Service::Http));
    }
    if let Some(addr) = listen.https {
        let l = TcpListener::bind(addr)
            .await
            .map_err(bind_err("https", addr))?;
        bound.https = l.local_addr().ok();
        tasks.spawn(accept_loop(shared.clone(), l, Service::Https));
    }
    if let Some(addr) = listen.smtp {
        let l = TcpListener::bind(addr)
            .await
            .map_err(bind_err("smtp", addr))?;
        bound.smtp = l.local_addr().ok();
        tasks.spawn(accept_loop(shared.clone(), l, Service::Smtp));
    }
    if let Some(addr) = listen.smtps {
        let l = TcpListener::bind(addr)
            .await
            .map_err(bind_err("smtps", addr))?;
        bound.smtps = l.local_addr().ok();
        tasks.spawn(accept_loop(shared.clone(), l, Service::Smtps));
    }
    if shared.config.api_token.is_none() && bound.https.is_some() {
        tracing::warn!(
            "no api_token_file: anyone who reaches the API can register and use this server"
        );
    }
    if shared.config.api_token.is_none() && shared.responses.is_some() {
        tracing::warn!(
            "[responses] enabled without an api_token_file: anyone who reaches the API can host content under this domain"
        );
    }
    tasks.spawn(sweeper(shared.clone()));
    tracing::info!(domain = %shared.config.domain, ?bound, "hexe-oracle listening");
    Ok(Running {
        bound,
        shared,
        tasks,
    })
}

async fn sweeper(shared: Arc<Shared>) {
    let mut tick = tokio::time::interval(Duration::from_secs(60));
    loop {
        tick.tick().await;
        let expired = shared.store.sweep(SystemTime::now());
        if let Some(responses) = &shared.responses {
            responses.retain(|client| shared.store.is_registered(client));
        }
        let (regs, count, bytes, unowned) = shared.store.stats();
        tracing::debug!(expired, regs, count, bytes, unowned, "store sweep");
    }
}

/// The DNS-01 TXT values (non-empty lines of the hook file).
async fn acme_txt(shared: &Shared) -> Vec<String> {
    let Some(path) = &shared.config.acme_txt_file else {
        return Vec::new();
    };
    let Ok(f) = tokio::fs::File::open(path).await else {
        return Vec::new();
    };
    let mut buf = String::new();
    if f.take(MAX_ACME_FILE)
        .read_to_string(&mut buf)
        .await
        .is_err()
    {
        return Vec::new();
    }
    buf.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && l.len() <= 255)
        .take(8)
        .map(str::to_owned)
        .collect()
}

/// Answers one query and records it when it names a payload.
async fn answer_dns(
    shared: &Shared,
    packet: &[u8],
    remote: SocketAddr,
    max_len: usize,
    proto: &str,
) -> Option<Vec<u8>> {
    let wants_acme = dns::parse_query(packet).is_ok_and(|q| {
        q.qtype == dns::rtype::TXT
            && q.labels
                .first()
                .is_some_and(|l| l.eq_ignore_ascii_case(b"_acme-challenge"))
    });
    let acme = if wants_acme {
        acme_txt(shared).await
    } else {
        Vec::new()
    };
    let (reply, outcome, query) = dns::respond(packet, &shared.config.zone, &acme, max_len)?;
    if let Some(q) = query {
        let name = q.name();
        if outcome == dns::Outcome::Answered {
            tracing::info!(
                %remote,
                proto,
                qtype = q.qtype,
                qtype_name = qtype_name(q.qtype),
                name = %name,
                "dns query"
            );
        } else {
            // Internet background noise (open-resolver scans): not worth a
            // line each at the default level.
            tracing::debug!(%remote, proto, qtype = q.qtype, name = %name, ?outcome, "dns query");
        }
        if outcome == dns::Outcome::Answered {
            let lower = q.name_lower();
            let cands = correlate::candidates(lower.as_bytes(), 8);
            if shared.store.owner(&cands).is_some() && shared.hit_limit.allow(remote.ip()) {
                let raw = packet
                    .get(..packet.len().min(MAX_DNS_RECORD))
                    .unwrap_or_default();
                shared.store.record(
                    &cands,
                    Hit {
                        at: SystemTime::now(),
                        remote,
                        host: name,
                        details: Details::Dns {
                            qtype: q.qtype,
                            raw: raw.to_vec(),
                        },
                    },
                );
            }
        }
    }
    Some(reply)
}

fn qtype_name(t: u16) -> &'static str {
    match t {
        1 => "A",
        2 => "NS",
        5 => "CNAME",
        6 => "SOA",
        12 => "PTR",
        15 => "MX",
        16 => "TXT",
        28 => "AAAA",
        33 => "SRV",
        65 => "HTTPS",
        255 => "ANY",
        257 => "CAA",
        _ => "other",
    }
}

async fn dns_udp(shared: Arc<Shared>, socket: UdpSocket) {
    let socket = Arc::new(socket);
    let inflight = Arc::new(tokio::sync::Semaphore::new(MAX_UDP_INFLIGHT));
    let mut buf = vec![0u8; 4096];
    loop {
        let (n, remote) = match socket.recv_from(&mut buf).await {
            Ok(x) => x,
            Err(e) => {
                tracing::debug!(error = %e, "dns/udp receive failed");
                continue;
            }
        };
        let packet = buf.get(..n).unwrap_or_default();
        if !shared.dns_limit.allow(remote.ip()) {
            // Response rate limiting: a flood (or a spoofed victim) gets a
            // truncated empty answer for every other query and nothing for
            // the rest; a real resolver retries over TCP.
            if shared
                .dns_over
                .fetch_add(1, Ordering::Relaxed)
                .is_multiple_of(2)
            {
                if let Some(reply) = dns::slip(packet) {
                    let _ = socket.try_send_to(&reply, remote);
                }
            }
            continue;
        }
        let Ok(permit) = inflight.clone().try_acquire_owned() else {
            // Overloaded: drop (the resolver retries).
            continue;
        };
        let packet = packet.to_vec();
        let shared = shared.clone();
        let socket = socket.clone();
        tokio::spawn(async move {
            let _permit = permit;
            if let Some(reply) = answer_dns(&shared, &packet, remote, dns::UDP_MAX, "udp").await {
                let _ = socket.send_to(&reply, remote).await;
            }
        });
    }
}

async fn dns_tcp(shared: Arc<Shared>, listener: TcpListener) {
    let conns = conn_limiter(&shared);
    loop {
        let (stream, remote) = match listener.accept().await {
            Ok(x) => x,
            Err(e) => {
                // Out of descriptors and the like: back off instead of
                // spinning on the error.
                tracing::debug!(error = %e, "dns/tcp accept failed");
                tokio::time::sleep(ACCEPT_BACKOFF).await;
                continue;
            }
        };
        let Some(slot) = conns.acquire(remote.ip()) else {
            continue;
        };
        let shared = shared.clone();
        tokio::spawn(async move {
            let _slot = slot;
            let total = Duration::from_secs(shared.config.limits.session_timeout_secs.max(1));
            let _ = tokio::time::timeout(total, dns_tcp_conn(&shared, stream, remote)).await;
        });
    }
}

async fn dns_tcp_conn(shared: &Shared, mut stream: TcpStream, remote: SocketAddr) {
    let idle = Duration::from_secs(shared.config.limits.idle_timeout_secs.clamp(1, 10));
    for _ in 0..MAX_TCP_QUERIES {
        let mut len = [0u8; 2];
        match tokio::time::timeout(idle, stream.read_exact(&mut len)).await {
            Ok(Ok(_)) => {}
            _ => return,
        }
        let n = usize::from(u16::from_be_bytes(len));
        let mut packet = vec![0u8; n];
        match tokio::time::timeout(idle, stream.read_exact(&mut packet)).await {
            Ok(Ok(_)) => {}
            _ => return,
        }
        let Some(reply) = answer_dns(shared, &packet, remote, dns::TCP_MAX, "tcp").await else {
            return;
        };
        let Ok(rlen) = u16::try_from(reply.len()) else {
            return;
        };
        let mut out = rlen.to_be_bytes().to_vec();
        out.extend(reply);
        if stream.write_all(&out).await.is_err() {
            return;
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum Service {
    Http,
    Https,
    Smtp,
    Smtps,
}

fn conn_limiter(shared: &Shared) -> Arc<ConnLimiter> {
    let l = &shared.config.limits;
    ConnLimiter::new(l.max_connections, l.max_connections_per_ip)
}

async fn accept_loop(shared: Arc<Shared>, listener: TcpListener, service: Service) {
    let conns = conn_limiter(&shared);
    loop {
        let (stream, remote) = match listener.accept().await {
            Ok(x) => x,
            Err(e) => {
                tracing::debug!(error = %e, ?service, "accept failed");
                tokio::time::sleep(ACCEPT_BACKOFF).await;
                continue;
            }
        };
        let Some(slot) = conns.acquire(remote.ip()) else {
            tracing::debug!(%remote, ?service, "connection limit; refused");
            continue;
        };
        let shared = shared.clone();
        tokio::spawn(async move {
            let _slot = slot;
            // The SMTP session ends itself at `session_timeout_secs` and
            // then records what it saw; this outer bound only catches a
            // handler that hangs past that, so it must not fire first.
            let total = Duration::from_secs(shared.config.limits.session_timeout_secs.max(1))
                + SESSION_GRACE;
            let _ = tokio::time::timeout(total, connection(&shared, stream, remote, service)).await;
        });
    }
}

async fn connection(shared: &Shared, stream: TcpStream, remote: SocketAddr, service: Service) {
    let _ = stream.set_nodelay(true);
    let handshake = Duration::from_secs(shared.config.limits.idle_timeout_secs.max(1));
    match service {
        Service::Http => http::serve(shared, stream, remote, false, None).await,
        Service::Smtp => smtp::serve(shared, stream, remote, TlsState::None).await,
        Service::Https | Service::Smtps => {
            let Some(acc) = shared.tls.clone() else {
                return;
            };
            let Ok(Ok(tls)) = tokio::time::timeout(handshake, acc.accept(stream)).await else {
                return;
            };
            if matches!(service, Service::Https) {
                let sni = tls
                    .get_ref()
                    .1
                    .server_name()
                    .map(|s| http::printable(s.as_bytes()));
                http::serve(shared, tls, remote, true, sni).await;
            } else {
                smtp::serve(shared, tls, remote, TlsState::Implicit).await;
            }
        }
    }
}
