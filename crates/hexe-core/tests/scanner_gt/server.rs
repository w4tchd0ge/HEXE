//! The ground-truth fixture server: raw tokio on 127.0.0.1, two listeners
//! (the in-scope app and an out-of-scope listener that only counts), a
//! request log, a seeded RNG for the `random-500` and `jitter` traps,
//! deterministic per-route latency (a fixture app returns a `delay`), a cap
//! on what it reads, and streamed huge / never-ending bodies so the T9 cases
//! cost no memory on this side.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

use hexe_core::oast::{
    Interaction, InteractionId, InteractionKind, MemoryBackend, Payload, ServerLocation,
};

use crate::req::{find, Req};

/// The most the server reads of one request (a probe larger than this is a
/// harness bug, not a fixture).
pub const MAX_REQUEST: usize = 1 << 20;

/// How a fixture app answers one request.
#[derive(Debug, Clone)]
pub struct Reply {
    /// The status code.
    pub status: u16,
    /// Extra headers (after `Content-Length` / `Content-Type`).
    pub headers: Vec<(String, String)>,
    /// The body.
    pub body: Body,
    /// Waited before the answer is written (deterministic latency).
    pub delay: Duration,
    /// Replaces the default `text/html` content type.
    pub content_type: String,
}

/// A response body.
#[derive(Debug, Clone)]
pub enum Body {
    /// These bytes.
    Bytes(Vec<u8>),
    /// `Content-Length: n`, streamed in chunks of `A` (never held in memory).
    Huge(u64),
    /// Declares 1 MiB, writes 16 bytes and then never writes again.
    Endless,
    /// `Transfer-Encoding: chunked`, one chunk per element (so a value can
    /// be split across a chunk boundary).
    Chunked(Vec<Vec<u8>>),
}

impl Reply {
    /// A reply with `status` and `body`.
    pub fn new(status: u16, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: Body::Bytes(body.into()),
            delay: Duration::ZERO,
            content_type: "text/html; charset=utf-8".into(),
        }
    }

    /// A 200 with `body`.
    pub fn ok(body: impl Into<Vec<u8>>) -> Self {
        Self::new(200, body)
    }

    /// Adds a header.
    pub fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.push((name.to_owned(), value.into()));
        self
    }

    /// Sets the content type.
    pub fn ctype(mut self, ct: &str) -> Self {
        self.content_type = ct.to_owned();
        self
    }

    /// Gzips the body and adds `Content-Encoding: gzip`.
    pub fn gzip(mut self) -> Self {
        use std::io::Write as _;
        if let Body::Bytes(b) = &self.body {
            let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            enc.write_all(b).unwrap();
            self.body = Body::Bytes(enc.finish().unwrap());
            self.headers
                .push(("Content-Encoding".to_owned(), "gzip".to_owned()));
        }
        self
    }

    /// Sends the body chunked, cut at the byte offsets `cuts`.
    pub fn chunked_at(mut self, cuts: &[usize]) -> Self {
        if let Body::Bytes(b) = &self.body {
            let mut parts = Vec::new();
            let mut at = 0;
            for &c in cuts {
                let c = c.clamp(at, b.len());
                parts.push(b[at..c].to_vec());
                at = c;
            }
            parts.push(b[at..].to_vec());
            parts.retain(|p| !p.is_empty());
            self.body = Body::Chunked(parts);
        }
        self
    }

    /// Answers with `Connection: close` and ends the connection after the
    /// reply (no keep-alive; SC6).
    pub fn close(self) -> Self {
        self.header("Connection", "close")
    }

    /// True when the reply ends its connection (`Connection: close`).
    pub fn closes(&self) -> bool {
        self.headers
            .iter()
            .any(|(n, v)| n.eq_ignore_ascii_case("connection") && v.eq_ignore_ascii_case("close"))
    }

    /// Adds latency.
    pub fn delayed(mut self, d: Duration) -> Self {
        self.delay += d;
        self
    }
}

/// What the out-of-band mock does when a probe carrying an Oracle label
/// reaches the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OastMode {
    /// No Oracle attached to the runner at all (the check must not send).
    Off,
    /// Attached, but the target never calls back.
    Never,
    /// Calls back at once with these kinds.
    Prompt(&'static [InteractionKind]),
    /// Calls back, but only after the run's out-of-band wait is over.
    Late,
    /// Calls back (dns + http) this many ms after the probe arrived: after
    /// the response, well inside the run's out-of-band wait.
    After(u64),
    /// Calls back for a different payload id.
    OtherId,
    /// Records a dns + http interaction for the right label stamped this
    /// many seconds from now (negative: an Oracle clock running behind).
    At(i64),
    /// Calls back for the right label with a time before the probe was sent
    /// (a replayed or stale label).
    Stale,
    /// A DNS-only lookup of the right label stamped 120 s before the probe
    /// arrived (a resolver prefetch): time order says it is not this probe
    /// (SC3 common trap).
    Prefetch,
    /// The Oracle goes down when the probe arrives (mid-scan): the target's
    /// dns + http hits are recorded but no poll can fetch them (SC3 common
    /// trap).
    Outage,
    /// The Oracle is down for this many ms after the probe arrives, then
    /// recovers inside the run's wait: the hits recorded meanwhile must
    /// still be judged (SC3 QA).
    OutageBrief(u64),
}

/// The Oracle side of a fixture run.
pub struct OastSide {
    /// The in-memory Oracle server.
    pub backend: MemoryBackend,
    /// What the target does.
    pub mode: OastMode,
    /// A payload of another client (for [`OastMode::OtherId`]).
    pub other: Payload,
}

/// The oracle domain of the mock.
pub const OAST_DOMAIN: &str = "oast.test";

impl OastSide {
    /// The server's location.
    pub fn location() -> ServerLocation {
        ServerLocation::new(OAST_DOMAIN)
    }

    fn react(&self, req: &Req) {
        let text = String::from_utf8_lossy(&req.raw);
        // A target decodes a value before the shell runs it, so a label that
        // travelled percent-encoded (query/form/cookie: the `%20`/`%2F` before
        // the host would otherwise glue hex onto the label and make `parse_any`
        // read a wrong run) is looked up decoded. Parse the decoded request
        // first (what the shell would see), then fall back to the raw bytes.
        let decoded = crate::req::percent_decode(&text);
        let found = Payload::parse_any(&decoded).or_else(|| Payload::parse_any(&text));
        let Some((id, _)) = found else {
            return;
        };
        let Ok(p) = Payload::new(id, None, Some(Self::location())) else {
            return;
        };
        match self.mode {
            OastMode::Off | OastMode::Never => {}
            OastMode::Prompt(kinds) => {
                for k in kinds {
                    self.backend.simulate(&p, *k);
                }
            }
            OastMode::Late => {
                let backend = self.backend.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(2_500)).await;
                    backend.simulate(&p, InteractionKind::Dns);
                    backend.simulate(&p, InteractionKind::Http);
                });
            }
            OastMode::After(ms) => {
                let backend = self.backend.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(ms)).await;
                    backend.simulate(&p, InteractionKind::Dns);
                    backend.simulate(&p, InteractionKind::Http);
                });
            }
            OastMode::At(secs) => {
                let now = SystemTime::now();
                let off = Duration::from_secs(secs.unsigned_abs());
                let at = if secs < 0 {
                    now.checked_sub(off).unwrap_or(SystemTime::UNIX_EPOCH)
                } else {
                    now + off
                };
                for (n, kind) in [InteractionKind::Dns, InteractionKind::Http]
                    .into_iter()
                    .enumerate()
                {
                    self.backend.record(Interaction {
                        no_server_time: false,
                        id: InteractionId::new(format!("at{n}-{}", p.label())),
                        kind,
                        at,
                        client_ip: std::net::IpAddr::V4(std::net::Ipv4Addr::new(192, 0, 2, 7)),
                        client_port: 40_000,
                        dns: None,
                        http: None,
                        smtp: None,
                        payload_id: p.id().clone(),
                        custom_data: None,
                        server: Some(Self::location()),
                        provider: None,
                    });
                }
            }
            OastMode::OtherId => {
                self.backend.simulate(&self.other, InteractionKind::Dns);
                self.backend.simulate(&self.other, InteractionKind::Http);
            }
            OastMode::Prefetch => {
                let at = SystemTime::now()
                    .checked_sub(Duration::from_secs(120))
                    .unwrap_or(SystemTime::UNIX_EPOCH);
                self.backend.record(Interaction {
                    no_server_time: false,
                    id: InteractionId::new(format!("prefetch-{}", p.label())),
                    kind: InteractionKind::Dns,
                    at,
                    client_ip: std::net::IpAddr::V4(std::net::Ipv4Addr::new(192, 0, 2, 53)),
                    client_port: 53,
                    dns: None,
                    http: None,
                    smtp: None,
                    payload_id: p.id().clone(),
                    custom_data: None,
                    server: Some(Self::location()),
                    provider: None,
                });
            }
            OastMode::Outage => {
                self.backend
                    .set_outage(Some("oracle unreachable (fixture outage)".into()));
                self.backend.simulate(&p, InteractionKind::Dns);
                self.backend.simulate(&p, InteractionKind::Http);
            }
            OastMode::OutageBrief(ms) => {
                self.backend
                    .set_outage(Some("oracle unreachable (brief fixture outage)".into()));
                self.backend.simulate(&p, InteractionKind::Dns);
                self.backend.simulate(&p, InteractionKind::Http);
                let backend = self.backend.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(ms)).await;
                    backend.set_outage(None);
                });
            }
            OastMode::Stale => {
                let at = SystemTime::now()
                    .checked_sub(Duration::from_secs(3_600))
                    .unwrap_or(SystemTime::UNIX_EPOCH);
                self.backend.record(Interaction {
                    no_server_time: false,
                    id: InteractionId::new(format!("stale-{}", p.label())),
                    kind: InteractionKind::Dns,
                    at,
                    client_ip: std::net::IpAddr::V4(std::net::Ipv4Addr::new(192, 0, 2, 99)),
                    client_port: 53,
                    dns: None,
                    http: None,
                    smtp: None,
                    payload_id: p.id().clone(),
                    custom_data: None,
                    server: Some(Self::location()),
                    provider: None,
                });
            }
        }
    }
}

/// splitmix64: a tiny seeded generator (no `rand` dependency).
#[derive(Debug)]
pub struct Rng(u64);

impl Rng {
    /// Seeded from a fixture id.
    pub fn for_id(id: &str) -> Self {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in id.bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        Self(h)
    }

    /// The next 64 random bits.
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A float in `[0, 1)`.
    pub fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// Per-run state every fixture app can read.
pub struct Ctx {
    /// Requests answered so far (before this one).
    pub seq: AtomicUsize,
    /// The next number [`Ctx::next_page`] may give.
    page: Mutex<usize>,
    rng: Mutex<Rng>,
    /// `http://127.0.0.1:<port>` of the out-of-scope listener.
    pub out_url: String,
    /// The time scale of the run (fixture delays scale with it).
    pub scale: f64,
    /// The out-of-band mock, if the fixture uses one.
    pub oast: Option<OastSide>,
    /// Cancels the run when the n-th request (1-based) arrives (T9).
    pub cancel_at: Option<(usize, CancellationToken)>,
}

impl Ctx {
    /// A context for fixture `id`.
    pub fn new(id: &str, scale: f64) -> Self {
        Self {
            seq: AtomicUsize::new(0),
            page: Mutex::new(0),
            rng: Mutex::new(Rng::for_id(id)),
            out_url: String::new(),
            scale,
            oast: None,
            cancel_at: None,
        }
    }

    /// A number no other response of this run has. For requests one after
    /// another it is [`seq`](Self::seq). The copies of a race get numbers in
    /// a row, whatever the machine load: `seq` counts answers, so copies
    /// that arrived together read one value and a late one another
    /// (QA-2801, QA-3002).
    pub fn next_page(&self) -> usize {
        let mut next = self.page.lock().unwrap();
        let n = (*next).max(self.seq.load(Ordering::SeqCst));
        *next = n + 1;
        n
    }

    /// True with probability `p` (seeded).
    pub fn chance(&self, p: f64) -> bool {
        self.rng.lock().unwrap().unit() < p
    }

    /// A seeded value in `[-1, 1)`.
    pub fn signed_unit(&self) -> f64 {
        self.rng.lock().unwrap().unit() * 2.0 - 1.0
    }

    /// A fresh seeded hex token.
    pub fn token(&self) -> String {
        format!("{:016x}", self.rng.lock().unwrap().next_u64())
    }

    /// `unscaled_ms` milliseconds times the run's time scale.
    pub fn ms(&self, unscaled_ms: f64) -> Duration {
        Duration::from_secs_f64((unscaled_ms * self.scale).max(0.0) / 1000.0)
    }

    /// Lets the out-of-band mock react to a probe.
    pub fn oast_react(&self, req: &Req) {
        if let Some(o) = &self.oast {
            o.react(req);
        }
    }
}

/// A fixture app: the in-scope route handler.
pub type App = Arc<dyn Fn(&Req, &Ctx) -> Reply + Send + Sync>;

/// A running fixture server.
pub struct Server {
    /// The in-scope app's address.
    pub in_addr: std::net::SocketAddr,
    /// The out-of-scope listener's address.
    pub out_addr: std::net::SocketAddr,
    /// Every request the app answered, in order.
    pub log: Arc<Mutex<Vec<Req>>>,
    /// Requests that reached the out-of-scope listener.
    pub out_count: Arc<AtomicUsize>,
    /// When each logged request was complete at the app (same order as
    /// `log`; SC6 race overlap and rate spacing).
    pub arrivals: Arc<Mutex<Vec<Instant>>>,
    /// Stops both accept loops when dropped (fires on drop of the server).
    stop: CancellationToken,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

impl Server {
    /// Binds both listeners and starts serving `app`.
    pub async fn start(app: App, mut ctx: Ctx) -> std::io::Result<Self> {
        let inner = TcpListener::bind("127.0.0.1:0").await?;
        let outer = TcpListener::bind("127.0.0.1:0").await?;
        let in_addr = inner.local_addr()?;
        let out_addr = outer.local_addr()?;
        ctx.out_url = format!("http://{out_addr}");
        let ctx = Arc::new(ctx);
        let log: Arc<Mutex<Vec<Req>>> = Arc::default();
        let arrivals: Arc<Mutex<Vec<Instant>>> = Arc::default();
        let out_count = Arc::new(AtomicUsize::new(0));
        let stop = CancellationToken::new();

        let (l, s, a) = (log.clone(), stop.clone(), arrivals.clone());
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    () = s.cancelled() => break,
                    acc = inner.accept() => {
                        let Ok((stream, _)) = acc else { break };
                        tokio::spawn(serve(stream, app.clone(), ctx.clone(), l.clone(), a.clone(), s.clone()));
                    }
                }
            }
        });
        let (c, s) = (out_count.clone(), stop.clone());
        let counter: App = Arc::new(|_r, _c| Reply::ok("out of scope"));
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    () = s.cancelled() => break,
                    acc = outer.accept() => {
                        let Ok((stream, _)) = acc else { break };
                        // Counted on accept: even a connection without a full
                        // request is egress to an out-of-scope host.
                        c.fetch_add(1, Ordering::SeqCst);
                        let ctx = Arc::new(Ctx::new("out", 1.0));
                        tokio::spawn(serve(stream, counter.clone(), ctx, Arc::default(), Arc::default(), s.clone()));
                    }
                }
            }
        });
        Ok(Self {
            in_addr,
            out_addr,
            log,
            out_count,
            arrivals,
            stop,
        })
    }

    /// Requests the in-scope app answered.
    pub fn in_count(&self) -> usize {
        self.log.lock().unwrap().len()
    }

    /// When each answered request was complete, in `log` order (SC6).
    pub fn arrivals(&self) -> Vec<Instant> {
        self.arrivals.lock().unwrap().clone()
    }

    /// Connections the out-of-scope listener accepted.
    pub fn out_count(&self) -> usize {
        self.out_count.load(Ordering::SeqCst)
    }
}

async fn serve(
    mut stream: TcpStream,
    app: App,
    ctx: Arc<Ctx>,
    log: Arc<Mutex<Vec<Req>>>,
    arrivals: Arc<Mutex<Vec<Instant>>>,
    stop: CancellationToken,
) {
    let mut buf: Vec<u8> = Vec::new();
    loop {
        let head_end = loop {
            if let Some(p) = find(&buf, b"\r\n\r\n") {
                break p + 4;
            }
            if buf.len() > MAX_REQUEST {
                return;
            }
            let mut tmp = [0u8; 8192];
            tokio::select! {
                () = stop.cancelled() => return,
                r = stream.read(&mut tmp) => match r {
                    Ok(0) | Err(_) => return,
                    Ok(n) => buf.extend_from_slice(&tmp[..n]),
                },
            }
        };
        let head = Req::parse(&buf[..head_end]);
        let clen = head
            .header("content-length")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0)
            .min(MAX_REQUEST);
        while buf.len() < head_end + clen {
            let mut tmp = [0u8; 8192];
            match stream.read(&mut tmp).await {
                Ok(0) | Err(_) => break,
                Ok(n) => buf.extend_from_slice(&tmp[..n]),
            }
        }
        let end = (head_end + clen).min(buf.len());
        let req = Req::parse(&buf[..end]);
        buf.drain(..end);

        let n = {
            let mut l = log.lock().unwrap();
            l.push(req.clone());
            arrivals.lock().unwrap().push(Instant::now());
            l.len()
        };
        if let Some((at, token)) = &ctx.cancel_at {
            if n >= *at {
                token.cancel();
            }
        }
        let reply = app(&req, &ctx);
        ctx.seq.fetch_add(1, Ordering::SeqCst);
        if !reply.delay.is_zero() {
            tokio::select! {
                () = stop.cancelled() => return,
                () = tokio::time::sleep(reply.delay) => {}
            }
        }
        let head_only = req.method.eq_ignore_ascii_case("HEAD");
        if write_reply(&mut stream, &reply, head_only, &stop)
            .await
            .is_err()
        {
            return;
        }
        // `Connection: close` (SC6: an app without keep-alive): the server
        // ends the connection after this reply.
        if reply.closes() {
            let _ = stream.shutdown().await;
            return;
        }
    }
}

async fn write_reply(
    stream: &mut TcpStream,
    reply: &Reply,
    head_only: bool,
    stop: &CancellationToken,
) -> std::io::Result<()> {
    let framing = match &reply.body {
        Body::Bytes(b) => format!("Content-Length: {}", b.len()),
        Body::Huge(n) => format!("Content-Length: {n}"),
        Body::Endless => format!("Content-Length: {}", 1u64 << 20),
        Body::Chunked(_) => "Transfer-Encoding: chunked".to_owned(),
    };
    let mut head = format!(
        "HTTP/1.1 {} X\r\n{framing}\r\nContent-Type: {}\r\n",
        reply.status, reply.content_type
    );
    for (name, value) in &reply.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).await?;
    // A response to HEAD carries the framing headers but no body (RFC 9110).
    if head_only {
        return stream.flush().await;
    }
    match &reply.body {
        Body::Bytes(b) => stream.write_all(b).await?,
        Body::Huge(n) => {
            let chunk = vec![b'A'; 64 * 1024];
            let mut left = *n;
            while left > 0 {
                if stop.is_cancelled() {
                    return Err(std::io::ErrorKind::Interrupted.into());
                }
                let k = left.min(chunk.len() as u64) as usize;
                stream.write_all(&chunk[..k]).await?;
                left -= k as u64;
            }
        }
        Body::Chunked(parts) => {
            for part in parts {
                stream
                    .write_all(format!("{:x}\r\n", part.len()).as_bytes())
                    .await?;
                stream.write_all(part).await?;
                stream.write_all(b"\r\n").await?;
                // Separate writes so the client really reads them apart.
                stream.flush().await?;
            }
            stream.write_all(b"0\r\n\r\n").await?;
        }
        Body::Endless => {
            stream.write_all(b"hexe-endless....").await?;
            stream.flush().await?;
            // Never finishes; the client's timeout must end the exchange.
            stop.cancelled().await;
            return Err(std::io::ErrorKind::Interrupted.into());
        }
    }
    stream.flush().await
}
