//! Integration tests for the shared send-plan primitive (F2), against a local
//! HTTP/1 server on 127.0.0.1 only. Covers the four send modes, the
//! single-packet/last-byte race window, `rate` throttling, `repeat` looping,
//! shared vs multi connection reuse, capture→rewrite `{{var}}` passing, and the
//! shared-vs-isolated cookie jar.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Barrier;
use tokio_util::sync::CancellationToken;

use hexe_core::http::HttpMessage;
use hexe_core::net::{Client, ClientConfig, Scheme, Target};
use hexe_core::send::{
    Capture, CaptureSource, CaptureVia, SendEngine, SendParams, SendPlan, Step, Sync,
};

/// The longest wait for a race: it only ends a hang.
const HANG: Duration = Duration::from_secs(60);

/// What the server saw, shared with the test.
#[derive(Default)]
struct Hits {
    conns: AtomicUsize,
    requests: AtomicUsize,
    heads: Mutex<Vec<Vec<u8>>>,
}

impl Hits {
    fn conn_count(&self) -> usize {
        self.conns.load(Ordering::SeqCst)
    }
    fn request_count(&self) -> usize {
        self.requests.load(Ordering::SeqCst)
    }
    fn heads(&self) -> Vec<Vec<u8>> {
        self.heads.lock().unwrap().clone()
    }
}

/// Starts the test server; returns its address and the hit log.
async fn start_server() -> (std::net::SocketAddr, Arc<Hits>) {
    start_gated_server(Arc::new(Barrier::new(1))).await
}

/// [`start_server`] that holds its answers until as many requests are in as
/// `gate` is wide. So a race that wide ends only if no request waits for the
/// answer to another; a busy machine changes nothing about that.
async fn start_gated_server(gate: Arc<Barrier>) -> (std::net::SocketAddr, Arc<Hits>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let hits = Arc::new(Hits::default());
    let srv = hits.clone();
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            srv.conns.fetch_add(1, Ordering::SeqCst);
            let hits = srv.clone();
            tokio::spawn(handle_conn(stream, hits, gate.clone()));
        }
    });
    (addr, hits)
}

/// Reads keep-alive requests off one connection and answers each.
async fn handle_conn(mut stream: TcpStream, hits: Arc<Hits>, gate: Arc<Barrier>) {
    let mut buf: Vec<u8> = Vec::new();
    loop {
        // Read until the head terminator arrives.
        let head_end = loop {
            if let Some(p) = find(&buf, b"\r\n\r\n") {
                break p + 4;
            }
            let mut tmp = [0u8; 4096];
            match stream.read(&mut tmp).await {
                Ok(0) => return,
                Ok(n) => buf.extend_from_slice(&tmp[..n]),
                Err(_) => return,
            }
        };
        let head = buf[..head_end].to_vec();
        // Consume any declared body so the next request parses cleanly.
        let clen = content_length(&head);
        while buf.len() < head_end + clen {
            let mut tmp = [0u8; 4096];
            match stream.read(&mut tmp).await {
                Ok(0) => break,
                Ok(n) => buf.extend_from_slice(&tmp[..n]),
                Err(_) => return,
            }
        }
        hits.heads.lock().unwrap().push(head.clone());
        let n = hits.requests.fetch_add(1, Ordering::SeqCst);
        buf.drain(..(head_end + clen).min(buf.len()));
        gate.wait().await;

        let body: &[u8] = if find(&head, b"/form").is_some() {
            b"<input name=\"csrf\" value=\"TOK-42\">"
        } else if find(&head, b"/hostile").is_some() {
            // A JSON string whose decoded value splits a header (QA-1840).
            b"{\"t\":\"x\\r\\nX-Injected: 1\\r\\n\\r\\nGET /smuggled HTTP/1.1\"}"
        } else {
            b"ok"
        };
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nSet-Cookie: sid=SESSION{}\r\n\r\n",
            body.len(),
            n
        );
        if stream.write_all(response.as_bytes()).await.is_err() {
            return;
        }
        if stream.write_all(body).await.is_err() {
            return;
        }
        let _ = stream.flush().await;
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn content_length(head: &[u8]) -> usize {
    let text = String::from_utf8_lossy(head);
    for line in text.split("\r\n") {
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                return value.trim().parse().unwrap_or(0);
            }
        }
    }
    0
}

fn engine() -> SendEngine {
    SendEngine::new(Client::new(ClientConfig::default()).unwrap())
}

fn target(addr: std::net::SocketAddr) -> Target {
    Target::new(Scheme::Http, addr.ip().to_string(), addr.port())
}

fn get(path: &str) -> HttpMessage {
    HttpMessage::request(format!("GET {path} HTTP/1.1\r\nHost: h\r\n\r\n").into_bytes())
}

#[tokio::test]
async fn single_mode_sends_one_request() {
    let (addr, hits) = start_server().await;
    let report = engine()
        .execute(
            &SendPlan::single(),
            &target(addr),
            &[Step::template(get("/a"))],
            &SendParams::default(),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(report.attempts(), 1);
    assert!(report.sole_exchange().is_some());
    assert_eq!(hits.request_count(), 1);
}

#[tokio::test]
async fn sequence_shared_conn_reuses_one_connection() {
    let (addr, hits) = start_server().await;
    let steps = [Step::template(get("/one")), Step::template(get("/two"))];
    let report = engine()
        .execute(
            &SendPlan::sequence_shared(),
            &target(addr),
            &steps,
            &SendParams::default(),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(report.attempts(), 2);
    assert_eq!(hits.request_count(), 2);
    // Both steps rode one keep-alive connection.
    assert_eq!(hits.conn_count(), 1);
}

#[tokio::test]
async fn sequence_multi_conn_opens_one_per_step() {
    let (addr, hits) = start_server().await;
    let steps = [Step::template(get("/one")), Step::template(get("/two"))];
    let report = engine()
        .execute(
            &SendPlan::sequence_multi(),
            &target(addr),
            &steps,
            &SendParams::default(),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(report.attempts(), 2);
    assert_eq!(hits.request_count(), 2);
    assert_eq!(hits.conn_count(), 2);
}

#[tokio::test]
async fn parallel_single_packet_fires_within_a_tight_window() {
    let n = 10;
    // The window is the time before the first answer, however long that is.
    let (addr, hits) = start_gated_server(Arc::new(Barrier::new(n))).await;
    let report = tokio::time::timeout(
        HANG,
        engine().execute(
            &SendPlan::parallel(n, Sync::SinglePacket),
            &target(addr),
            &[Step::insertion(get("/race"))],
            &SendParams::default(),
            &CancellationToken::new(),
        ),
    )
    .await
    .expect("no copy waits for the answer to another")
    .unwrap();
    let ok = report.iterations[0]
        .runs
        .iter()
        .filter(|r| r.exchange().is_some())
        .count();
    assert_eq!(ok, n, "every raced request got a response");
    assert_eq!(hits.conn_count(), n);
    assert_eq!(hits.request_count(), n);
}

#[tokio::test]
async fn last_byte_sync_also_races() {
    let n = 6;
    let (addr, hits) = start_gated_server(Arc::new(Barrier::new(n))).await;
    tokio::time::timeout(
        HANG,
        engine().execute(
            &SendPlan::parallel(n, Sync::LastByte),
            &target(addr),
            &[Step::insertion(get("/race"))],
            &SendParams::default(),
            &CancellationToken::new(),
        ),
    )
    .await
    .expect("no copy waits for the answer to another")
    .unwrap();
    assert_eq!(hits.request_count(), n);
}

#[tokio::test]
async fn rate_throttles_request_starts() {
    let (addr, _hits) = start_server().await;
    // 50 req/s = 20 ms spacing; 5 repeats ⇒ ≥ 80 ms for the last four gaps.
    let plan = SendPlan::single().with_repeat(5).with_rate(50.0);
    let start = Instant::now();
    let report = engine()
        .execute(
            &plan,
            &target(addr),
            &[Step::template(get("/r"))],
            &SendParams::default(),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    let elapsed = start.elapsed();
    assert_eq!(report.iterations.len(), 5);
    assert!(
        elapsed >= Duration::from_millis(70),
        "rate spacing held, elapsed {elapsed:?}"
    );
}

#[tokio::test]
async fn repeat_loops_the_whole_plan() {
    let (addr, hits) = start_server().await;
    let report = engine()
        .execute(
            &SendPlan::single().with_repeat(3),
            &target(addr),
            &[Step::template(get("/x"))],
            &SendParams::default(),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(report.iterations.len(), 3);
    assert_eq!(report.attempts(), 3);
    assert_eq!(hits.request_count(), 3);
}

#[tokio::test]
async fn capture_rewrite_passes_a_var_between_steps() {
    let (addr, hits) = start_server().await;
    let fetch = Step::template(get("/form")).with_capture(Capture {
        name: "csrf".into(),
        source: CaptureSource::Body,
        via: CaptureVia::Regex(Box::new(
            regex::bytes::Regex::new(r#"name="csrf" value="([^"]+)""#).unwrap(),
        )),
        required: true,
    });
    let submit = Step::insertion(HttpMessage::request(
        b"POST /submit HTTP/1.1\r\nHost: h\r\nX-Token: {{csrf}}\r\nContent-Length: 0\r\n\r\n"
            .to_vec(),
    ));
    engine()
        .execute(
            &SendPlan::sequence_shared(),
            &target(addr),
            &[fetch, submit],
            &SendParams::default(),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    let heads = hits.heads();
    assert_eq!(heads.len(), 2);
    let submit_head = String::from_utf8_lossy(&heads[1]);
    assert!(
        submit_head.contains("X-Token: TOK-42"),
        "captured token was interpolated into step 2: {submit_head}"
    );
}

#[tokio::test]
async fn cookie_jar_is_shared_by_default() {
    let (addr, hits) = start_server().await;
    let steps = [
        Step::template(get("/first")),
        Step::template(get("/second")),
    ];
    engine()
        .execute(
            &SendPlan::sequence_shared(),
            &target(addr),
            &steps,
            &SendParams::default(),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    let heads = hits.heads();
    let second = String::from_utf8_lossy(&heads[1]);
    assert!(
        second.contains("Cookie: sid=SESSION0"),
        "step 2 carried the jar's cookie: {second}"
    );
}

// --- F2 adversarial hardening (QA-1030..1035) ---------------------------------

/// A server that accepts connections, reads the request head, then holds the
/// connection open forever without answering. Models a server that hangs during
/// the race. Returns its address and a guard task handle to keep it alive.
async fn start_blackhole_server() -> (std::net::SocketAddr, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(AtomicUsize::new(0));
    let seen2 = seen.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            seen2.fetch_add(1, Ordering::SeqCst);
            // Own the stream in a task that drains but never replies, so the
            // connection stays open with no response (the race must still
            // release its barrier and time out).
            tokio::spawn(async move {
                let mut tmp = [0u8; 4096];
                while let Ok(n) = stream.read(&mut tmp).await {
                    if n == 0 {
                        break;
                    }
                }
            });
        }
    });
    (addr, seen)
}

/// Regression (QA-1030): a tiny-but-valid rate must not panic the engine (the
/// `1.0 / rate` → `Duration` overflow path). The plan runs its one request.
#[tokio::test]
async fn tiny_rate_does_not_panic_the_engine() {
    let (addr, hits) = start_server().await;
    let plan = SendPlan::single().with_rate(1e-30);
    let report = engine()
        .execute(
            &plan,
            &target(addr),
            &[Step::template(get("/tiny"))],
            &SendParams::default(),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(report.attempts(), 1);
    assert_eq!(hits.request_count(), 1);
}

/// QA-1031: when the server hangs mid-race, the shared barrier still releases
/// every primed connection and the per-request timeout fails them all — no
/// task is left blocked forever.
#[tokio::test]
async fn race_against_a_hanging_server_times_out_without_deadlock() {
    let (addr, seen) = start_blackhole_server().await;
    let n = 8;
    let params = SendParams {
        timeout: Some(Duration::from_millis(400)),
        ..SendParams::default()
    };
    let started = Instant::now();
    let report = tokio::time::timeout(
        Duration::from_secs(10),
        engine().execute(
            &SendPlan::parallel(n, Sync::SinglePacket),
            &target(addr),
            &[Step::insertion(get("/hang"))],
            &params,
            &CancellationToken::new(),
        ),
    )
    .await
    .expect("race must not deadlock")
    .unwrap();
    let runs = &report.iterations[0].runs;
    assert_eq!(runs.len(), n, "one result per copy, in launch order");
    assert!(
        runs.iter().all(|r| r.result.is_err()),
        "every copy failed against the hanging server"
    );
    assert!(
        runs.iter()
            .any(|r| matches!(&r.result, Err(e) if e.is_timeout())),
        "failures are timeouts"
    );
    assert!(seen.load(Ordering::SeqCst) >= 1, "server saw the race");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "finished near the timeout, not hung"
    );
}

/// QA-1032: if every connection fails (nothing is listening), the race returns
/// one error per copy promptly — the barrier (sized to the successes) is never
/// waited on, so there is no deadlock.
#[tokio::test]
async fn race_with_all_connections_refused_returns_errors_not_a_hang() {
    // A port nothing listens on, and held for the whole test: bound but not
    // listening, so connecting is refused and no other test can get it.
    let held = tokio::net::TcpSocket::new_v4().unwrap();
    held.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let addr = held.local_addr().unwrap();
    let n = 5;
    let report = tokio::time::timeout(
        Duration::from_secs(10),
        engine().execute(
            &SendPlan::parallel(n, Sync::LastByte),
            &target(addr),
            &[Step::insertion(get("/x"))],
            &SendParams::default(),
            &CancellationToken::new(),
        ),
    )
    .await
    .expect("refused race must not deadlock")
    .unwrap();
    let runs = &report.iterations[0].runs;
    assert_eq!(runs.len(), n);
    assert!(runs.iter().all(|r| r.result.is_err()));
}

/// QA-1033: a token cancelled before the race starts returns cancelled runs
/// promptly, opening no connections to the server.
#[tokio::test]
async fn race_cancelled_up_front_returns_without_connecting() {
    let (addr, hits) = start_server().await;
    let cancel = CancellationToken::new();
    cancel.cancel();
    let report = tokio::time::timeout(
        Duration::from_secs(5),
        engine().execute(
            &SendPlan::parallel(4, Sync::SinglePacket),
            &target(addr),
            &[Step::insertion(get("/x"))],
            &SendParams::default(),
            &cancel,
        ),
    )
    .await
    .expect("cancelled race must not hang")
    .unwrap();
    // The plan body is skipped the moment the loop sees cancellation.
    assert!(report.attempts() <= 4);
    assert_eq!(hits.request_count(), 0, "no request reached the server");
}

/// QA-1034: the race handles the N=1 and larger-N widths — the barrier is
/// correctly sized in both cases.
#[tokio::test]
async fn race_widths_one_and_many_all_succeed() {
    let (addr, hits) = start_server().await;
    for n in [1usize, 24] {
        let report = engine()
            .execute(
                &SendPlan::parallel(n, Sync::SinglePacket),
                &target(addr),
                &[Step::insertion(get("/race"))],
                &SendParams::default(),
                &CancellationToken::new(),
            )
            .await
            .unwrap();
        let ok = report.iterations[0]
            .runs
            .iter()
            .filter(|r| r.exchange().is_some())
            .count();
        assert_eq!(ok, n, "all {n} copies answered");
    }
    assert_eq!(hits.request_count(), 25);
}

#[tokio::test]
async fn cookie_jar_opt_out_isolates_a_step() {
    let (addr, hits) = start_server().await;
    let steps = [
        Step::template(get("/first")),
        Step::template(get("/second")).without_cookie_jar(),
    ];
    engine()
        .execute(
            &SendPlan::sequence_shared(),
            &target(addr),
            &steps,
            &SendParams::default(),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    let heads = hits.heads();
    let second = String::from_utf8_lossy(&heads[1]);
    assert!(
        !second.contains("Cookie:"),
        "opted-out step sent no jar cookie: {second}"
    );
}

// ---- Q3: a target per step, the race over distinct requests ----------------

#[tokio::test]
async fn a_step_with_its_own_target_goes_there() {
    let (a, hits_a) = start_server().await;
    let (b, hits_b) = start_server().await;
    let steps = [
        Step::template(get("/on-a")),
        Step::template(get("/on-b")).with_target(target(b)),
        Step::template(get("/on-a-again")),
    ];
    let report = engine()
        .execute(
            &SendPlan::sequence_multi(),
            &target(a),
            &steps,
            &SendParams::default(),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(report.attempts(), 3);
    assert_eq!(hits_a.request_count(), 2);
    assert_eq!(hits_b.request_count(), 1);
    assert!(String::from_utf8_lossy(&hits_b.heads()[0]).starts_with("GET /on-b "));
}

/// `sequence, one connection` with mixed targets: consecutive steps to the
/// same target share a connection; a change of target opens a new one.
#[tokio::test]
async fn shared_conn_is_kept_per_run_of_one_target() {
    let (a, hits_a) = start_server().await;
    let (b, hits_b) = start_server().await;
    let steps = [
        Step::template(get("/1")),
        Step::template(get("/2")),
        Step::template(get("/3")).with_target(target(b)),
        Step::template(get("/4")).with_target(target(b)),
        Step::template(get("/5")),
    ];
    engine()
        .execute(
            &SendPlan::sequence_shared(),
            &target(a),
            &steps,
            &SendParams::default(),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(hits_a.request_count(), 3);
    assert_eq!(hits_b.request_count(), 2);
    // /1 /2 on one connection, /5 on a new one (the run of a was broken).
    assert_eq!(hits_a.conn_count(), 2);
    assert_eq!(hits_b.conn_count(), 1);
}

#[tokio::test]
async fn target_vars_follow_the_steps_target() {
    let (a, _) = start_server().await;
    let (b, hits_b) = start_server().await;
    let steps = [Step::template(HttpMessage::request(
        b"GET /x HTTP/1.1\r\nHost: {{target.authority}}\r\n\r\n".to_vec(),
    ))
    .with_target(target(b))];
    engine()
        .execute(
            &SendPlan::single(),
            &target(a),
            &steps,
            &SendParams::default(),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    let head = String::from_utf8_lossy(&hits_b.heads()[0]).into_owned();
    assert!(
        head.contains(&format!("Host: 127.0.0.1:{}", b.port())),
        "{head}"
    );
}

#[tokio::test]
async fn a_race_over_distinct_requests_sends_each_once_together() {
    // One gate for both servers: neither answers before all three are in.
    let gate = Arc::new(Barrier::new(3));
    let (a, hits_a) = start_gated_server(gate.clone()).await;
    let (b, hits_b) = start_gated_server(gate).await;
    let steps = [
        Step::template(get("/r1")),
        Step::template(get("/r2")),
        Step::template(get("/r3")).with_target(target(b)),
    ];
    let report = tokio::time::timeout(
        HANG,
        engine().execute(
            &SendPlan::parallel(steps.len(), Sync::SinglePacket),
            &target(a),
            &steps,
            &SendParams::default(),
            &CancellationToken::new(),
        ),
    )
    .await
    .expect("no request waits for the answer to another")
    .unwrap();
    let runs = &report.iterations[0].runs;
    assert_eq!(runs.len(), 3);
    assert_eq!(
        runs.iter().map(|r| r.index).collect::<Vec<_>>(),
        vec![0, 1, 2],
        "each run names its own step"
    );
    assert!(runs.iter().all(|r| r.exchange().is_some()));
    assert_eq!(hits_a.conn_count(), 2, "one connection each");
    assert_eq!(hits_b.conn_count(), 1);
    let mut paths: Vec<String> = hits_a
        .heads()
        .iter()
        .chain(hits_b.heads().iter())
        .map(|h| {
            String::from_utf8_lossy(h)
                .lines()
                .next()
                .unwrap_or("")
                .to_owned()
        })
        .collect();
    paths.sort();
    assert_eq!(
        paths,
        vec!["GET /r1 HTTP/1.1", "GET /r2 HTTP/1.1", "GET /r3 HTTP/1.1"]
    );
}

#[tokio::test]
async fn a_race_with_a_step_count_other_than_parallel_is_refused() {
    let (a, hits) = start_server().await;
    let steps = [Step::template(get("/1")), Step::template(get("/2"))];
    let out = engine()
        .execute(
            &SendPlan::parallel(3, Sync::SinglePacket),
            &target(a),
            &steps,
            &SendParams::default(),
            &CancellationToken::new(),
        )
        .await;
    assert!(out.is_err());
    assert_eq!(hits.conn_count(), 0, "nothing sent");
}

/// The opt-in length fix runs after `{{var}}` rendering, so a captured value
/// that changes the body length is framed right.
#[tokio::test]
async fn the_length_fix_runs_after_rendering() {
    let (addr, hits) = start_server().await;
    let fetch = Step::template(get("/form")).with_capture(Capture {
        name: "csrf".into(),
        source: CaptureSource::Body,
        via: CaptureVia::Regex(Box::new(
            regex::bytes::Regex::new(r#"value="([^"]+)""#).unwrap(),
        )),
        required: true,
    });
    let post = Step::template(HttpMessage::request(
        b"POST /p HTTP/1.1\r\nHost: h\r\nContent-Length: 2\r\n\r\nt={{csrf}}".to_vec(),
    ))
    .with_content_length_fix();
    engine()
        .execute(
            &SendPlan::sequence_shared(),
            &target(addr),
            &[fetch, post],
            &SendParams::default(),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    let head = String::from_utf8_lossy(&hits.heads()[1]).into_owned();
    assert!(
        head.contains("Content-Length: 8"),
        "t=TOK-42 is 8 bytes: {head}"
    );
}

/// `execute_observed` reports each run as it lands, in order.
#[tokio::test]
async fn observed_runs_arrive_in_order() {
    let (addr, _) = start_server().await;
    let steps = [Step::template(get("/1")), Step::template(get("/2"))];
    let mut seen = Vec::new();
    let report = engine()
        .execute_observed(
            &SendPlan::sequence_shared(),
            &target(addr),
            &steps,
            &SendParams::default(),
            &CancellationToken::new(),
            &mut |run| seen.push((run.index, run.exchange().is_some())),
        )
        .await
        .unwrap();
    assert_eq!(seen, vec![(0, true), (1, true)]);
    assert_eq!(report.attempts(), 2);
}

/// A step's own timeout bounds it even when the plan has none.
#[tokio::test]
async fn a_step_timeout_bounds_that_step() {
    let (addr, _accepted) = start_blackhole_server().await;
    let step = Step::template(get("/slow")).with_timeout(Duration::from_millis(200));
    let started = Instant::now();
    let report = engine()
        .execute(
            &SendPlan::single(),
            &target(addr),
            &[step],
            &SendParams::default(),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    assert!(started.elapsed() < Duration::from_secs(5));
    let run = &report.iterations[0].runs[0];
    assert!(
        matches!(&run.result, Err(e) if e.is_timeout()),
        "{:?}",
        run.result
    );
}

// --- Q3 review (QA-1840/1841) -------------------------------------------------

/// QA-1840: a captured value holding CR/LF (here a JSON string a hostile
/// response decodes to a header break and a second request) is refused for
/// a placeholder in the request head: nothing more reaches the wire. In the
/// body the same value is sent as raw bytes.
#[tokio::test]
async fn a_captured_line_break_never_splits_the_next_head() {
    let (addr, hits) = start_server().await;
    let capture = || Capture {
        name: "t".into(),
        source: CaptureSource::Body,
        via: CaptureVia::Json("t".into()),
        required: true,
    };
    let steps = [
        Step::template(get("/hostile")).with_capture(capture()),
        Step::template(HttpMessage::request(
            b"GET /next HTTP/1.1\r\nHost: h\r\nX-T: {{t}}\r\n\r\n".to_vec(),
        )),
    ];
    let report = engine()
        .execute(
            &SendPlan::sequence_shared(),
            &target(addr),
            &steps,
            &SendParams::default(),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(hits.request_count(), 1, "the second head was never sent");
    let last = report.iterations[0].runs.last().unwrap();
    assert!(
        matches!(
            &last.result,
            Err(hexe_core::send::SendError::Step(
                hexe_core::send::StepError::UnsafeValue(n)
            )) if n == "t"
        ),
        "{:?}",
        last.result
    );

    // In the body the value is raw bytes, not re-interpreted.
    let (addr, hits) = start_server().await;
    let body = b"{{t}}";
    let mut req = format!(
        "POST /next HTTP/1.1\r\nHost: h\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    req.extend_from_slice(body);
    let steps = [
        Step::template(get("/hostile")).with_capture(capture()),
        Step::template(HttpMessage::request(req)).with_content_length_fix(),
    ];
    engine()
        .execute(
            &SendPlan::sequence_multi(),
            &target(addr),
            &steps,
            &SendParams::default(),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(hits.request_count(), 2);
    let heads = hits.heads();
    assert!(String::from_utf8_lossy(&heads[1]).starts_with("POST /next "));
    assert!(!heads
        .iter()
        .any(|h| String::from_utf8_lossy(h).contains("/smuggled")));
}

/// QA-1841: in a mixed-target plan one host's cookies never ride another
/// host's request; a host's own later step still gets them.
#[tokio::test]
async fn the_cookie_jar_is_kept_per_host() {
    let (a, hits_a) = start_server().await;
    let (b, hits_b) = start_server().await;
    let other = Target::new(Scheme::Http, "localhost", b.port());
    let steps = [
        Step::template(get("/a1")),
        Step::template(get("/b1")).with_target(other.clone()),
        Step::template(get("/a2")),
        Step::template(get("/b2")).with_target(other),
    ];
    engine()
        .execute(
            &SendPlan::sequence_multi(),
            &target(a),
            &steps,
            &SendParams::default(),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    let ha = hits_a.heads();
    let hb = hits_b.heads();
    assert_eq!((ha.len(), hb.len()), (2, 2));
    let b1 = String::from_utf8_lossy(&hb[0]).into_owned();
    assert!(!b1.contains("Cookie:"), "a's cookie leaked to b: {b1}");
    assert!(String::from_utf8_lossy(&ha[1]).contains("Cookie: sid=SESSION0"));
    assert!(String::from_utf8_lossy(&hb[1]).contains("Cookie: sid=SESSION0"));
}

/// A plan-target step after a step with its own target sees the plan's
/// `target.*` again.
#[tokio::test]
async fn target_vars_return_to_the_plans_target() {
    let (a, hits_a) = start_server().await;
    let (b, _) = start_server().await;
    let host = |p: &str| {
        HttpMessage::request(
            format!("GET {p} HTTP/1.1\r\nHost: {{{{target.authority}}}}\r\n\r\n").into_bytes(),
        )
    };
    let steps = [
        Step::template(host("/b")).with_target(target(b)),
        Step::template(host("/a")),
    ];
    engine()
        .execute(
            &SendPlan::sequence_multi(),
            &target(a),
            &steps,
            &SendParams::default(),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    let head = String::from_utf8_lossy(&hits_a.heads()[0]).into_owned();
    assert!(
        head.contains(&format!("Host: 127.0.0.1:{}", a.port())),
        "{head}"
    );
}
