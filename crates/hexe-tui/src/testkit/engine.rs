//! Engines for UI tests: a scripted [`FakeEngine`] and a [`RealEngine`] rig.
//!
//! [`FakeEngine`] has no network and no handle: it is a script of
//! [`EngineNotice`]s the [`super::App`] driver delivers through the real
//! notice channel and [`crate::app::apply_notices`] after each step. Replies
//! fire on a dispatched key action ([`FakeEngine::on`]) or once a state
//! predicate holds ([`FakeEngine::when`]). Tools that call the engine
//! through an `EngineHandle` (history queries, Recast sends) see no
//! engine; test those with the tool-level fakes (`HistoryApi`,
//! `InterceptApi`) or a [`RealEngine`].
//!
//! [`RealEngine`] is the W1 rig: the real [`Engine`] with its data
//! directory in a temp dir, the proxy on `127.0.0.1:0`, plus loopback
//! origins ([`echo_origin`], [`counting_origin`], [`fixed_origin`]). No external network.

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

use crate::action::Action;
use crate::app::AppState;
use crate::engine::notice::{self, EngineNotice, ListenerState, Snapshot};
use crate::engine::{DataPaths, Engine, EngineOptions};

/// How long [`RealEngine::wait_for`] and the other waits for an event wait
/// before failing the test. It ends a hang and measures nothing: a passing
/// wait returns with the event. With 10 s, a gate on a machine shared with
/// other builds ran into it (QA-2651, QA-3067).
pub const WAIT: Duration = Duration::from_secs(60);

/// How often a loop that looks every `every_ms` may look before it gives up:
/// for [`WAIT`], and for its reason.
pub const fn polls(every_ms: u64) -> u64 {
    WAIT.as_secs() * 1000 / every_ms
}

/// How long a test waits before it takes it that nothing more will come:
/// `quiet`, and five times that while work on this machine has to wait for the
/// processor, the disk or memory. The engine's answer takes longer then too,
/// and a wait that ends before it makes right code look wrong (QA-3102).
/// Under 100 ms it stays as it is: that is one step of a loop that looks
/// again. Linux only (`/proc/pressure`); elsewhere it is always `quiet`.
pub fn quiet_here(quiet: Duration) -> Duration {
    let busy = |what| {
        std::fs::read_to_string(format!("/proc/pressure/{what}")).is_ok_and(|text| stalls(&text))
    };
    if quiet >= Duration::from_millis(100) && ["cpu", "io", "memory"].into_iter().any(busy) {
        return quiet * 5;
    }
    quiet
}

/// How long a loop that takes notices until none comes waits for the next one:
/// [`quiet_here`], but only for a while, then `quiet` again. A run or a job
/// sends something every 250 ms as long as it goes on, and a loop that waits
/// longer than that would end only with it.
pub struct Quiet {
    quiet: Duration,
    here: Duration,
    until: tokio::time::Instant,
}

impl Quiet {
    /// For a loop that starts now.
    pub fn new(quiet: Duration) -> Self {
        Self::with(quiet, quiet_here(quiet))
    }

    fn with(quiet: Duration, here: Duration) -> Self {
        Self {
            quiet,
            here,
            until: tokio::time::Instant::now() + here * 2,
        }
    }

    /// The next notice, or `None` when none came.
    pub async fn next(&self, rx: &mut mpsc::Receiver<EngineNotice>) -> Option<EngineNotice> {
        let early = tokio::time::Instant::now() < self.until;
        let wait = if early { self.here } else { self.quiet };
        tokio::time::timeout(wait, rx.recv()).await.ok().flatten()
    }
}

/// Whether a pressure file says that something had to wait for more than a
/// tenth of the last ten seconds (`some avg10=17.44 avg60=…`).
fn stalls(text: &str) -> bool {
    let share = text.split(['=', ' ']).nth(2);
    share.is_some_and(|s| s.parse::<f32>().is_ok_and(|percent| percent > 10.0))
}

/// How long a test engine may take to start. `Engine::start` waits for
/// room for its startup notices, and the test reads nothing until it
/// returns: a channel too small for them used to hang the run for good
/// (QA-2721); now it fails here, loudly.
pub const START_BOUND: Duration = Duration::from_secs(60);

/// What a stalled start says.
pub const START_STALLED: &str =
    "engine start stalled: its startup notices do not fit the test's notice channel (QA-2721)";

/// Awaits an engine start for at most [`START_BOUND`]; a start that has
/// not returned by then panics with [`START_STALLED`]. The one bound
/// every test rig's start goes through (`Engine::start`,
/// `Engine::start_bounded`).
pub async fn bounded_start<T>(start: impl std::future::Future<Output = T>) -> T {
    start_within(START_BOUND, start).await
}

/// [`bounded_start`] with the bound given.
async fn start_within<T>(bound: Duration, start: impl std::future::Future<Output = T>) -> T {
    match tokio::time::timeout(bound, start).await {
        Ok(started) => started,
        Err(_) => panic!("{START_STALLED}"),
    }
}

#[cfg(test)]
mod start_tests {
    use super::*;

    /// QA-2721: a start that never returns fails the test with what
    /// stalled; it does not hang the run.
    #[tokio::test]
    #[should_panic(expected = "engine start stalled")]
    async fn a_start_that_never_returns_fails_loudly() {
        start_within(Duration::from_millis(20), std::future::pending::<()>()).await;
    }

    #[tokio::test]
    async fn a_start_that_returns_is_handed_through() {
        assert_eq!(bounded_start(async { 7 }).await, 7);
    }

    /// QA-3102: a busy machine is told from an idle one, and a file that says
    /// neither counts as idle.
    #[test]
    fn a_busy_machine_is_told_from_an_idle_one() {
        assert!(stalls(
            "some avg10=84.66 avg60=72.06 avg300=50.76 total=1\n"
        ));
        assert!(!stalls(
            "some avg10=2.80 avg60=72.06 avg300=50.76 total=1\n"
        ));
        assert!(!stalls("") && !stalls("no pressure here"));
        let step = Duration::from_millis(50);
        assert_eq!(quiet_here(step), step);
    }

    /// QA-3102: a run that goes on sends a notice every 250 ms. The longer
    /// wait of a busy machine ends all the same.
    #[tokio::test]
    async fn a_steady_sender_does_not_hold_the_longer_wait() {
        let (tx, mut rx) = mpsc::channel(8);
        let sender = tokio::spawn(async move {
            while tx.send(EngineNotice::HistoryAnnotated).await.is_ok() {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        });
        let quiet = Quiet::with(Duration::from_millis(20), Duration::from_millis(200));
        let all = async {
            let mut seen = 0;
            while quiet.next(&mut rx).await.is_some() {
                seen += 1;
            }
            seen
        };
        let seen = tokio::time::timeout(WAIT, all).await;
        assert!(seen.is_ok_and(|n| n > 0));
        sender.abort();
    }
}

/// What makes a scripted reply fire.
enum Trigger {
    /// Every time the driver dispatches this action from a key.
    Action(Action),
    /// Once, the first time the predicate holds after a step.
    When(Box<dyn Fn(&AppState) -> bool>),
}

struct Rule {
    trigger: Trigger,
    replies: Vec<EngineNotice>,
    spent: bool,
}

/// A scripted engine (see the module docs).
#[derive(Default)]
pub struct FakeEngine {
    rules: Vec<Rule>,
    queued: VecDeque<EngineNotice>,
    delivered: Vec<EngineNotice>,
}

impl std::fmt::Debug for FakeEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeEngine")
            .field("rules", &self.rules.len())
            .field("queued", &self.queued)
            .field("delivered", &self.delivered.len())
            .finish()
    }
}

impl FakeEngine {
    /// An engine with no script.
    pub fn new() -> Self {
        Self::default()
    }

    /// Queues `notice` for the driver's next step.
    pub fn push(&mut self, notice: EngineNotice) -> &mut Self {
        self.queued.push_back(notice);
        self
    }

    /// Replies with `replies` every time a key dispatches `action`.
    pub fn on(
        &mut self,
        action: Action,
        replies: impl IntoIterator<Item = EngineNotice>,
    ) -> &mut Self {
        self.rules.push(Rule {
            trigger: Trigger::Action(action),
            replies: replies.into_iter().collect(),
            spent: false,
        });
        self
    }

    /// Replies with `replies` once, after the first step that leaves
    /// `pred` true.
    pub fn when(
        &mut self,
        pred: impl Fn(&AppState) -> bool + 'static,
        replies: impl IntoIterator<Item = EngineNotice>,
    ) -> &mut Self {
        self.rules.push(Rule {
            trigger: Trigger::When(Box::new(pred)),
            replies: replies.into_iter().collect(),
            spent: false,
        });
        self
    }

    /// Every notice delivered so far, in order.
    pub fn delivered(&self) -> &[EngineNotice] {
        &self.delivered
    }

    /// The notices due after a step that dispatched `action` (if it came
    /// from a key) and left `state`.
    pub(super) fn due(&mut self, action: Option<&Action>, state: &AppState) -> Vec<EngineNotice> {
        let mut out: Vec<EngineNotice> = self.queued.drain(..).collect();
        for rule in &mut self.rules {
            let fire = match &rule.trigger {
                Trigger::Action(a) => action == Some(a),
                Trigger::When(pred) => !rule.spent && pred(state),
            };
            if fire {
                rule.spent = true;
                out.extend(rule.replies.iter().cloned());
            }
        }
        self.delivered.extend(out.iter().cloned());
        out
    }
}

/// Ready-made notices for scripts.
pub mod notices {
    use super::*;

    /// The listener is running on `addr`.
    pub fn running(addr: &str) -> EngineNotice {
        EngineNotice::Listener(ListenerState::Running(parse(addr)))
    }

    /// The listener stopped on `addr` because of `reason`.
    pub fn stopped(addr: &str, reason: &str) -> EngineNotice {
        EngineNotice::Listener(ListenerState::Stopped {
            addr: parse(addr),
            reason: reason.to_owned(),
        })
    }

    /// The intercept toggle as the engine reports it.
    pub fn intercept(enabled: bool, pending: usize) -> EngineNotice {
        EngineNotice::InterceptToggled { enabled, pending }
    }

    /// A resync snapshot.
    pub fn resync(history: u64, pending: usize, intercept: bool) -> EngineNotice {
        EngineNotice::Resync(Snapshot {
            history,
            pending,
            intercept,
            dropped: 0,
        })
    }

    fn parse(addr: &str) -> SocketAddr {
        match addr.parse() {
            Ok(a) => a,
            Err(e) => panic!("bad socket address `{addr}` in a test script: {e}"),
        }
    }
}

/// The W1 rig: a real engine on loopback with temp data directories.
#[derive(Debug)]
pub struct RealEngine {
    /// The engine; shut it down with [`RealEngine::shutdown`].
    pub engine: Engine,
    /// The bounded UI notice channel, as the event loop reads it.
    pub rx: mpsc::Receiver<EngineNotice>,
    /// The data directory (CA, history); removed on drop.
    pub dir: tempfile::TempDir,
    /// Every notice [`RealEngine::wait_for`] has read, in order.
    pub seen: Vec<EngineNotice>,
}

impl RealEngine {
    /// Options for an engine under `dir`, proxy on `127.0.0.1:0`, intercept
    /// off, upstream TLS verified, Oracle off.
    pub fn options(dir: &std::path::Path) -> EngineOptions {
        EngineOptions {
            paths: Some(DataPaths::under(dir)),
            listen: SocketAddr::from(([127, 0, 0, 1], 0)),
            intercept_on_start: false,
            upstream_tls_verify: true,
            oracle: None,
            jobs: Default::default(),
            keychain: Default::default(),
            plugins_dir: None,
            data_dir: None,
            checks_dir: None,
            casts_dir: None,
            recipes_dir: None,
            vars_file: None,
            hooks_file: None,
            intrusive_checks: false,
            apprentice: Default::default(),
            upstream: Default::default(),
            example: None,
        }
    }

    /// Starts an engine with [`RealEngine::options`] (bounded by
    /// [`START_BOUND`]).
    pub async fn start() -> Self {
        Self::start_with(notice::UI_CHANNEL_CAPACITY, |_| {}).await
    }

    /// Starts an engine with a notice channel of `capacity`, after `edit`
    /// adjusted the default options.
    pub async fn start_with(capacity: usize, edit: impl FnOnce(&mut EngineOptions)) -> Self {
        let dir = match tempfile::tempdir() {
            Ok(d) => d,
            Err(e) => panic!("temp dir: {e}"),
        };
        let mut opts = Self::options(dir.path());
        edit(&mut opts);
        let (tx, rx) = notice::channel(capacity);
        let engine = match tokio::time::timeout(START_BOUND, Engine::start(opts, tx)).await {
            Ok(Ok(e)) => e,
            Ok(Err(e)) => panic!("engine start: {e}"),
            Err(_) => panic!("{START_STALLED}"),
        };
        // The scanner checks compile on a background task (so the app never
        // waits for them); tests that run a check right away do.
        let deadline = tokio::time::Instant::now() + WAIT;
        while engine.handle().scanner_registry().is_empty() {
            assert!(
                tokio::time::Instant::now() < deadline,
                "the scanner checks never loaded"
            );
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        Self {
            engine,
            rx,
            dir,
            seen: Vec::new(),
        }
    }

    /// Reads notices until one satisfies `want`; panics after [`WAIT`]
    /// with everything seen.
    pub async fn wait_for(
        &mut self,
        what: &str,
        want: impl Fn(&EngineNotice) -> bool,
    ) -> EngineNotice {
        let deadline = tokio::time::Instant::now() + WAIT;
        loop {
            match tokio::time::timeout_at(deadline, self.rx.recv()).await {
                Ok(Some(n)) => {
                    self.seen.push(n.clone());
                    if want(&n) {
                        return n;
                    }
                }
                Ok(None) => panic!("notice channel closed waiting for {what}"),
                Err(_) => panic!("timed out waiting for {what}; saw {:#?}", self.seen),
            }
        }
    }

    /// The proxy's bound address, from its `Running` notice.
    pub async fn proxy_addr(&mut self) -> SocketAddr {
        match self
            .wait_for("listener running", |n| {
                matches!(n, EngineNotice::Listener(ListenerState::Running(_)))
            })
            .await
        {
            EngineNotice::Listener(ListenerState::Running(a)) => a,
            other => panic!("{other:?}"),
        }
    }

    /// The history database path.
    pub fn db_path(&self) -> PathBuf {
        DataPaths::under(self.dir.path()).history_db
    }

    /// Shuts the engine down and starts a new one on the same data
    /// directory (persistence across restarts).
    pub async fn restart(self) -> Self {
        let RealEngine { engine, dir, .. } = self;
        engine.shutdown(Duration::from_secs(3)).await;
        let (tx, rx) = notice::channel(notice::UI_CHANNEL_CAPACITY);
        let engine = match Engine::start(Self::options(dir.path()), tx).await {
            Ok(e) => e,
            Err(e) => panic!("engine restart: {e}"),
        };
        Self {
            engine,
            rx,
            dir,
            seen: Vec::new(),
        }
    }

    /// Shuts the engine down within `bound`.
    pub async fn shutdown(self, bound: Duration) {
        self.engine.shutdown(bound).await;
    }
}

/// Binds a loopback listener on a free port.
async fn listen() -> (TcpListener, SocketAddr) {
    let listener = match TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).await {
        Ok(l) => l,
        Err(e) => panic!("bind: {e}"),
    };
    match listener.local_addr() {
        Ok(a) => (listener, a),
        Err(e) => panic!("local_addr: {e}"),
    }
}

/// Reads one request head (and a `Content-Length` body) from `s`.
async fn read_request(s: &mut TcpStream) -> Option<Vec<u8>> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        match s.read(&mut chunk).await {
            Ok(0) | Err(_) => return None,
            Ok(n) => buf.extend_from_slice(chunk.get(..n)?),
        }
        if buf.len() > 1 << 20 {
            return None;
        }
    };
    let head = String::from_utf8_lossy(buf.get(..head_end)?).to_ascii_lowercase();
    let body_len = head
        .lines()
        .find_map(|l| l.strip_prefix("content-length:"))
        .and_then(|v| v.trim().parse::<usize>().ok())
        .unwrap_or(0)
        .min(1 << 20);
    while buf.len() < head_end + body_len {
        match s.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(chunk.get(..n)?),
        }
    }
    Some(buf)
}

/// A loopback HTTP/1.1 origin that answers every request with `200 OK`,
/// `text/plain`, the request's bytes as the body, and closes.
pub async fn echo_origin() -> SocketAddr {
    let (listener, addr) = listen().await;
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            tokio::spawn(async move {
                let Some(req) = read_request(&mut s).await else {
                    return;
                };
                let mut resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    req.len()
                )
                .into_bytes();
                resp.extend_from_slice(&req);
                let _ = s.write_all(&resp).await;
            });
        }
    });
    addr
}

/// [`echo_origin`] that also counts the connections it accepts (to prove
/// that nothing was sent).
pub async fn counting_origin() -> (SocketAddr, Arc<AtomicUsize>) {
    let (listener, addr) = listen().await;
    let count = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&count);
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            seen.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let Some(req) = read_request(&mut s).await else {
                    return;
                };
                let mut resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    req.len()
                )
                .into_bytes();
                resp.extend_from_slice(&req);
                let _ = s.write_all(&resp).await;
            });
        }
    });
    (addr, count)
}

/// A loopback origin that answers every request with exactly `response`
/// and closes.
pub async fn fixed_origin(response: &'static [u8]) -> SocketAddr {
    let (listener, addr) = listen().await;
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            tokio::spawn(async move {
                if read_request(&mut s).await.is_some() {
                    let _ = s.write_all(response).await;
                }
            });
        }
    });
    addr
}

/// Sends `request` (raw bytes) to `addr` and reads until the peer closes.
pub async fn roundtrip(addr: SocketAddr, request: &[u8]) -> Vec<u8> {
    let mut s = match TcpStream::connect(addr).await {
        Ok(s) => s,
        Err(e) => panic!("connect {addr}: {e}"),
    };
    if let Err(e) = s.write_all(request).await {
        panic!("write to {addr}: {e}");
    }
    let mut out = Vec::new();
    match tokio::time::timeout(WAIT, s.read_to_end(&mut out)).await {
        Ok(Ok(_)) => out,
        Ok(Err(e)) => panic!("read from {addr}: {e}"),
        Err(_) => panic!("no close from {addr} within {WAIT:?}"),
    }
}
