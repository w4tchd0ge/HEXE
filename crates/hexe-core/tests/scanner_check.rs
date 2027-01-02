//! End-to-end tests for the scanner check runner (M5), against a configurable
//! local HTTP/1 server on 127.0.0.1 only. Covers: a single signature check
//! firing an Issue on a vulnerable response and staying quiet on a safe one;
//! calibration suppressing dynamic-junk false positives; a capture→rewrite
//! sequence (CSRF token lifted in step 1, patched into step 2, detect on step
//! 2); required-capture-missing → inconclusive; `kind=single` and a one-step
//! sequence producing identical runs (one path); `max_requests` capping; a
//! time-based probe; and probe rows landing in history with `ToolSource::Scanner`
//! + an `origin_ref`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

use hexe_core::history::{HistoryStore, StoreOptions, ToolSource};
use hexe_core::http::HttpMessage;
use hexe_core::insertion::{discover, Context};
use hexe_core::net::{Client, ClientConfig, Scheme, Target};
use hexe_core::scanner::{Check, InsertionTarget, NoFileResolver, ScanRunner, Verdict};
use hexe_core::send::SendEngine;

/// How the test server answers a request (returned by the handler closure).
struct Reply {
    status: u16,
    body: Vec<u8>,
    delay: Duration,
}

impl Reply {
    fn ok(body: impl Into<Vec<u8>>) -> Self {
        Self {
            status: 200,
            body: body.into(),
            delay: Duration::ZERO,
        }
    }
}

type Handler = Arc<dyn Fn(&[u8]) -> Reply + Send + Sync>;

/// Starts a server whose every request is answered by `handler`. Returns its
/// address and a counter of requests served.
async fn start_server(handler: Handler) -> (std::net::SocketAddr, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let count = Arc::new(AtomicUsize::new(0));
    let srv_count = count.clone();
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            let handler = handler.clone();
            let count = srv_count.clone();
            tokio::spawn(handle_conn(stream, handler, count));
        }
    });
    (addr, count)
}

async fn handle_conn(mut stream: TcpStream, handler: Handler, count: Arc<AtomicUsize>) {
    let mut buf: Vec<u8> = Vec::new();
    loop {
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
        let clen = content_length(&buf[..head_end]);
        while buf.len() < head_end + clen {
            let mut tmp = [0u8; 4096];
            match stream.read(&mut tmp).await {
                Ok(0) => break,
                Ok(n) => buf.extend_from_slice(&tmp[..n]),
                Err(_) => return,
            }
        }
        let request = buf[..head_end + clen].to_vec();
        buf.drain(..(head_end + clen).min(buf.len()));
        count.fetch_add(1, Ordering::SeqCst);

        let reply = handler(&request);
        if !reply.delay.is_zero() {
            tokio::time::sleep(reply.delay).await;
        }
        let head = format!(
            "HTTP/1.1 {} X\r\nContent-Length: {}\r\nContent-Type: text/html\r\n\r\n",
            reply.status,
            reply.body.len()
        );
        if stream.write_all(head.as_bytes()).await.is_err() {
            return;
        }
        if stream.write_all(&reply.body).await.is_err() {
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

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    find(hay, needle).is_some()
}

fn engine() -> SendEngine {
    SendEngine::new(Client::new(ClientConfig::default()).unwrap())
}

fn target(addr: std::net::SocketAddr) -> Target {
    Target::new(Scheme::Http, addr.ip().to_string(), addr.port())
}

fn request(raw: impl Into<Vec<u8>>) -> HttpMessage {
    HttpMessage::request(raw.into())
}

fn load(toml: &str) -> Check {
    Check::from_toml(toml.as_bytes(), &NoFileResolver).expect("check loads")
}

async fn store() -> HistoryStore {
    HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap()
}

/// A single signature check: the `root:…:0:0:` passwd marker.
const SIG_CHECK: &str = r#"
    [check]
    id = "passwd-sig"
    name = "Password-file disclosure"
    kind = "single"
    severity = "high"
    tags = ["lfi"]
    payloads = ["VULNMARK"]
    [check.detect]
    mode = "any"
      [[check.detect.of]]
      type = "signature"
      patterns = ["root:.*:0:0:"]
    [check.run]
    calibrate = false
"#;

#[tokio::test]
async fn single_check_fires_an_issue_on_a_vulnerable_response() {
    // Vulnerable: reflect the passwd file when the marker is present.
    let handler: Handler = Arc::new(|req: &[u8]| {
        if contains(req, b"VULNMARK") {
            Reply::ok(b"<pre>root:x:0:0:root:/root:/bin/bash</pre>".to_vec())
        } else {
            Reply::ok(b"ok".to_vec())
        }
    });
    let (addr, _n) = start_server(handler).await;
    let runner = ScanRunner::new(engine()).with_history(store().await);
    let check = load(SIG_CHECK);
    let it = InsertionTarget::template(
        target(addr),
        request("GET /?q={{payload.transformed}} HTTP/1.1\r\nHost: h\r\n\r\n"),
    )
    .with_context(Context::ParamValue);

    let report = runner
        .run(&check, &it, "scan-1", &CancellationToken::new())
        .await
        .unwrap();

    let issue = report.issue().expect("an issue");
    assert_eq!(issue.check_id, "passwd-sig");
    assert_eq!(issue.name, "Password-file disclosure");
    assert_eq!(issue.severity, hexe_core::findings::Severity::High);
    assert!(issue.confidence > 0.0);
    assert!(!issue.hit.txns.is_empty(), "evidence points at a txn");
    // Promotes to a ScanIssue finding draft.
    let draft = issue.to_finding_draft();
    assert_eq!(
        draft.origin.as_ref().unwrap().kind,
        hexe_core::findings::OriginKind::ScanIssue
    );
    assert!(draft.origin.as_ref().unwrap().reference.contains("scan-1"));
}

#[tokio::test]
async fn single_check_stays_quiet_on_a_safe_response() {
    let handler: Handler = Arc::new(|_req: &[u8]| Reply::ok(b"all good, nothing here".to_vec()));
    let (addr, _n) = start_server(handler).await;
    let runner = ScanRunner::new(engine()).with_history(store().await);
    let check = load(SIG_CHECK);
    let it = InsertionTarget::template(
        target(addr),
        request("GET /?q={{payload.transformed}} HTTP/1.1\r\nHost: h\r\n\r\n"),
    );
    let report = runner
        .run(&check, &it, "scan-1", &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(report.verdict, Verdict::NotMatched);
    assert!(report.issue().is_none());
}

/// A dynamic page: a fresh random nonce of varying length every response (no
/// echo of the input) — the archetypal false-positive trap for `diff`.
fn dynamic_handler() -> Handler {
    let seq = Arc::new(AtomicUsize::new(0));
    Arc::new(move |_req: &[u8]| {
        let n = seq.fetch_add(1, Ordering::SeqCst);
        // Pseudo-random, request-independent junk of varying length.
        let mix = (n.wrapping_mul(2_654_435_761)) ^ 0x9e37_79b9;
        let len = 24 + (mix % 48);
        let mut body = format!("<html>token={mix:x} ").into_bytes();
        body.extend(std::iter::repeat_n(b'.', len));
        body.extend_from_slice(b"</html>");
        Reply::ok(body)
    })
}

fn diff_check(control_samples: usize) -> String {
    format!(
        r#"
        [check]
        id = "diff-probe"
        kind = "single"
        payloads = ["BENIGN"]
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "diff"
          dimensions = ["length", "body_similarity"]
        [check.run]
        calibrate = true
        control_samples = {control_samples}
        "#
    )
}

#[tokio::test]
async fn calibration_suppresses_dynamic_junk_false_positives() {
    let (addr, _n) = start_server(dynamic_handler()).await;
    let runner = ScanRunner::new(engine()).with_history(store().await);
    let it = || {
        InsertionTarget::template(
            target(addr),
            request("GET /?q={{payload.transformed}} HTTP/1.1\r\nHost: h\r\n\r\n"),
        )
    };

    // With no controls (baseline only, floor 1.0), the random junk reads as a
    // divergence — the classic false positive.
    let no_controls = load(&diff_check(0));
    let fp = runner
        .run(&no_controls, &it(), "fp", &CancellationToken::new())
        .await
        .unwrap();
    assert!(
        fp.verdict.matched(),
        "without controls the dynamic page false-positives"
    );

    // With controls, the control distribution absorbs the junk and the test is
    // within noise — suppressed.
    let calibrated = load(&diff_check(2));
    let suppressed = runner
        .run(&calibrated, &it(), "cal", &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(
        suppressed.verdict,
        Verdict::NotMatched,
        "calibration suppresses the false positive"
    );
}

/// A CSRF session: GET /form issues a token; POST /submit accepts only when the
/// `X-CSRF` header carries it, answering with a detectable marker.
fn csrf_handler(serve_token: bool) -> Handler {
    Arc::new(move |req: &[u8]| {
        if contains(req, b"GET /form") {
            if serve_token {
                Reply::ok(b"<input name=\"csrf\" value=\"TOK-A1\">".to_vec())
            } else {
                Reply::ok(b"<p>no token on this page</p>".to_vec())
            }
        } else if contains(req, b"POST /submit") {
            if contains(req, b"X-CSRF: TOK-A1") {
                Reply::ok(b"CSRF-ACCEPTED: mutation applied".to_vec())
            } else {
                Reply::ok(b"CSRF rejected".to_vec())
            }
        } else {
            Reply::ok(b"?".to_vec())
        }
    })
}

/// A sequence: capture the CSRF token in step 1, patch it into step 2's header,
/// detect on step 2. (`rewrite.point` addresses a header value — the one
/// taxonomy mapping that resolves on `main` pending F3.)
const CSRF_SEQUENCE: &str = r#"
    [check]
    id = "csrf-seq"
    name = "CSRF capture-rewrite"
    kind = "sequence"
    payloads = ["x"]
    [[check.step]]
    id = "fetch"
    source = "template"
    request = "GET /form HTTP/1.1\nHost: h\n"
      [[check.step.capture]]
      name = "csrf"
      from = "body"
      via = "regex"
      pattern = "name=\"csrf\" value=\"([^\"]+)\""
      required = true
    [[check.step]]
    id = "submit"
    source = "insertion"
      [[check.step.rewrite]]
      point = "header.value:X-CSRF"
      value = "{{csrf}}"
    [check.detect]
    on = "submit"
    mode = "any"
      [[check.detect.of]]
      type = "signature"
      patterns = ["CSRF-ACCEPTED"]
    [check.run]
    calibrate = false
"#;

fn submit_target(addr: std::net::SocketAddr) -> InsertionTarget {
    // The insertion (submit) step's request; the X-CSRF placeholder is rewritten
    // with the captured token before it is sent.
    InsertionTarget::template(
        target(addr),
        request(
            "POST /submit HTTP/1.1\r\nHost: h\r\nX-CSRF: PLACEHOLDER\r\nContent-Length: 0\r\n\r\n",
        ),
    )
}

#[tokio::test]
async fn sequence_capture_rewrite_detects_on_the_later_step() {
    let (addr, _n) = start_server(csrf_handler(true)).await;
    let runner = ScanRunner::new(engine()).with_history(store().await);
    let check = load(CSRF_SEQUENCE);
    let report = runner
        .run(
            &check,
            &submit_target(addr),
            "scan-seq",
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    assert!(
        report.verdict.matched(),
        "the captured token patched into step 2 is accepted: {:?}",
        report.verdict
    );
}

#[tokio::test]
async fn required_capture_missing_is_inconclusive() {
    // The form no longer carries the token → the required capture fails.
    let (addr, _n) = start_server(csrf_handler(false)).await;
    let runner = ScanRunner::new(engine()).with_history(store().await);
    let check = load(CSRF_SEQUENCE);
    let report = runner
        .run(
            &check,
            &submit_target(addr),
            "scan-seq",
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    assert!(
        report.verdict.inconclusive(),
        "a missing required capture is inconclusive, not safe: {:?}",
        report.verdict
    );
}

/// CRASHDECODE-4: a capture of a whole list from a response over the limit.
/// Optional: the check goes on, a match counts, and a miss names the reason.
/// Required: the sequence stops before the next step.
#[tokio::test]
async fn a_capture_too_large_to_read_stops_only_a_required_one() {
    use hexe_core::send::MAX_JSON_CAPTURE_BODY;
    for (required, vulnerable) in [(false, true), (false, false), (true, true)] {
        let submits = Arc::new(AtomicUsize::new(0));
        let seen = submits.clone();
        let (addr, _n) = start_server(Arc::new(move |req: &[u8]| {
            if contains(req, b"GET /form") {
                let pad = "x".repeat(MAX_JSON_CAPTURE_BODY);
                return Reply::ok(format!("{{\"list\":[1],\"pad\":\"{pad}\"}}"));
            }
            seen.fetch_add(1, Ordering::SeqCst);
            Reply::ok(if vulnerable { "CSRF-ACCEPTED" } else { "no" })
        }))
        .await;
        let check = CSRF_SEQUENCE
            .replace("via = \"regex\"", "via = \"json\"")
            .replace(r#""name=\"csrf\" value=\"([^\"]+)\"""#, "\"list\"")
            .replace("required = true", &format!("required = {required}"));
        let report = ScanRunner::new(engine())
            .run(
                &load(&check),
                &submit_target(addr),
                "scan-large",
                &CancellationToken::new(),
            )
            .await
            .unwrap();
        let case = format!("required {required}, vulnerable {vulnerable}");
        let sent = submits.load(Ordering::SeqCst);
        assert_eq!(sent == 0, required, "{case}: {sent} submits");
        if vulnerable && !required {
            assert!(report.verdict.matched(), "{case}: {:?}", report.verdict);
        } else {
            assert!(
                matches!(&report.verdict, Verdict::Inconclusive { reason } if reason.contains("not read")),
                "{case}: {:?}",
                report.verdict
            );
        }
    }
}

#[tokio::test]
async fn single_and_one_step_sequence_run_identically() {
    let handler: Handler = Arc::new(|req: &[u8]| {
        if contains(req, b"VULNMARK") {
            Reply::ok(b"root:x:0:0:root".to_vec())
        } else {
            Reply::ok(b"ok".to_vec())
        }
    });
    let (addr, _n) = start_server(handler).await;
    let runner = ScanRunner::new(engine()).with_history(store().await);
    let it = || {
        InsertionTarget::template(
            target(addr),
            request("GET /?q={{payload.transformed}} HTTP/1.1\r\nHost: h\r\n\r\n"),
        )
    };

    let single = load(SIG_CHECK);
    let sequence = load(
        r#"
        [check]
        id = "passwd-sig"
        name = "Password-file disclosure"
        kind = "sequence"
        severity = "high"
        payloads = ["VULNMARK"]
        [[check.step]]
        id = "probe"
        source = "insertion"
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "signature"
          patterns = ["root:.*:0:0:"]
        [check.run]
        calibrate = false
        "#,
    );

    let a = runner
        .run(&single, &it(), "s", &CancellationToken::new())
        .await
        .unwrap();
    let b = runner
        .run(&sequence, &it(), "s", &CancellationToken::new())
        .await
        .unwrap();
    assert!(a.verdict.matched() && b.verdict.matched());
    assert_eq!(
        a.requests_sent, b.requests_sent,
        "one path, one request each"
    );
    assert_eq!(a.transactions.len(), b.transactions.len());
}

#[tokio::test]
async fn max_requests_caps_the_run() {
    let handler: Handler = Arc::new(|_req: &[u8]| Reply::ok(b"ok".to_vec()));
    let (addr, served) = start_server(handler).await;
    let runner = ScanRunner::new(engine());
    let check = load(
        r#"
        [check]
        id = "capped"
        kind = "single"
        payloads = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"]
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "signature"
          patterns = ["never-matches-this"]
        [check.run]
        calibrate = false
        max_requests = 3
        "#,
    );
    let it = InsertionTarget::template(
        target(addr),
        request("GET /?q={{payload.transformed}} HTTP/1.1\r\nHost: h\r\n\r\n"),
    );
    let report = runner
        .run(&check, &it, "cap", &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(report.requests_sent, 3, "budget capped at 3");
    assert_eq!(served.load(Ordering::SeqCst), 3, "only 3 requests went out");
    // SC1 review R2: seven payloads were never sent, so "not matched" would
    // claim more than the run tested.
    match &report.verdict {
        Verdict::Inconclusive { reason } => assert!(
            reason.contains("budget exhausted"),
            "the reason names the budget: {reason}"
        ),
        other => panic!("a run cut short by max_requests is inconclusive, got {other:?}"),
    }
}

/// SC1 review R2, the other side: a run whose every payload fits the budget
/// exactly is an ordinary "not matched".
#[tokio::test]
async fn a_run_that_fits_its_budget_is_not_inconclusive() {
    let handler: Handler = Arc::new(|_req: &[u8]| Reply::ok(b"ok".to_vec()));
    let (addr, served) = start_server(handler).await;
    let runner = ScanRunner::new(engine());
    let check = load(
        r#"
        [check]
        id = "fits"
        kind = "single"
        payloads = ["a", "b", "c"]
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "signature"
          patterns = ["never-matches-this"]
        [check.run]
        calibrate = false
        max_requests = 3
        "#,
    );
    let it = InsertionTarget::template(
        target(addr),
        request("GET /?q={{payload.transformed}} HTTP/1.1\r\nHost: h\r\n\r\n"),
    );
    let report = runner
        .run(&check, &it, "fits", &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(served.load(Ordering::SeqCst), 3);
    assert_eq!(report.verdict, Verdict::NotMatched);
}

/// SC1 review R2: a match whose `recheck` round no longer fits the budget
/// is not reported as an issue on one look, and the run says the budget ran
/// out. (`[check.run] recheck` is the renamed `confirm`.)
#[tokio::test]
async fn a_recheck_cut_by_the_budget_is_inconclusive_budget_exhausted() {
    let handler: Handler = Arc::new(|req: &[u8]| {
        if find(req, b"hexeHIT").is_some() {
            Reply::ok(b"SQL syntax error near hexeHIT".to_vec())
        } else {
            Reply::ok(b"ok".to_vec())
        }
    });
    let (addr, served) = start_server(handler).await;
    let runner = ScanRunner::new(engine());
    let check = load(
        r#"
        [check]
        id = "recheck-cut"
        kind = "single"
        payloads = ["hexeHIT"]
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "signature"
          patterns = ["SQL syntax"]
        [check.run]
        calibrate = false
        recheck = true
        max_requests = 1
        "#,
    );
    let it = InsertionTarget::template(
        target(addr),
        request("GET /?q={{payload.transformed}} HTTP/1.1\r\nHost: h\r\n\r\n"),
    );
    let report = runner
        .run(&check, &it, "recheck", &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(served.load(Ordering::SeqCst), 1, "the budget is a hard cap");
    match &report.verdict {
        Verdict::Inconclusive { reason } => assert!(
            reason.contains("budget exhausted"),
            "the reason names the budget: {reason}"
        ),
        other => panic!("an unrechecked match is inconclusive, got {other:?}"),
    }
}

/// QA-1156: an oversized request body short-circuits to an inconclusive
/// verdict promptly, without sending a single probe (no splice, no 47 MiB
/// upload, no 47 MiB history row), so the scan never appears to hang.
#[tokio::test]
async fn an_oversized_request_body_is_bounded_and_does_not_hang() {
    // A server that would answer if anything reached it (it must not).
    let handler: Handler = Arc::new(|_req: &[u8]| Reply::ok(b"ok".to_vec()));
    let (addr, served) = start_server(handler).await;
    let runner = ScanRunner::new(engine()).with_history(store().await);
    let check = load(SIG_CHECK);
    // A 16 MiB body, past the 8 MiB scan cap.
    let mut raw =
        b"POST /?q={{payload.transformed}} HTTP/1.1\r\nHost: h\r\nContent-Length: 16777216\r\n\r\n"
            .to_vec();
    raw.extend(std::iter::repeat_n(b'a', 16 << 20));
    let it =
        InsertionTarget::template(target(addr), request(raw)).with_context(Context::ParamValue);

    let started = std::time::Instant::now();
    let report = runner
        .run(&check, &it, "big", &CancellationToken::new())
        .await
        .unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "oversized scan must complete promptly, took {:?}",
        started.elapsed()
    );
    assert_eq!(
        report.requests_sent, 0,
        "no probe is sent for an oversized body"
    );
    assert_eq!(
        served.load(Ordering::SeqCst),
        0,
        "the origin is never contacted"
    );
    match report.verdict {
        Verdict::Inconclusive { reason } => {
            assert!(reason.contains("too large"), "{reason}");
        }
        other => panic!("expected inconclusive, got {other:?}"),
    }

    // A normal-size body still scans and detects (no weakening).
    let handler2: Handler = Arc::new(|req: &[u8]| {
        if contains(req, b"VULNMARK") {
            Reply::ok(b"<pre>root:x:0:0:root:/root:/bin/bash</pre>".to_vec())
        } else {
            Reply::ok(b"ok".to_vec())
        }
    });
    let (addr2, _n) = start_server(handler2).await;
    let normal = InsertionTarget::template(
        target(addr2),
        request("GET /?q={{payload.transformed}} HTTP/1.1\r\nHost: h\r\n\r\n"),
    )
    .with_context(Context::ParamValue);
    let report2 = runner
        .run(&check, &normal, "small", &CancellationToken::new())
        .await
        .unwrap();
    assert!(
        matches!(report2.verdict, Verdict::Matched(_)),
        "normal-size detection must still fire: {:?}",
        report2.verdict
    );
}

#[tokio::test]
async fn time_probe_fires_on_an_injected_delay() {
    // A 300 ms delay only when the marker is present; the baseline is fast.
    let handler: Handler = Arc::new(|req: &[u8]| {
        let mut r = Reply::ok(b"ok".to_vec());
        if contains(req, b"SLOWMARK") {
            r.delay = Duration::from_millis(300);
        }
        r
    });
    let (addr, _n) = start_server(handler).await;
    let runner = ScanRunner::new(engine());
    let check = load(
        r#"
        [check]
        id = "time"
        kind = "single"
        severity = "high"
        payloads = ["SLOWMARK"]
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "time"
          threshold_ms = 150
          samples = 1
        [check.run]
        calibrate = true
        control_samples = 1
        "#,
    );
    let it = InsertionTarget::template(
        target(addr),
        request("GET /?q={{payload.transformed}} HTTP/1.1\r\nHost: h\r\n\r\n"),
    );
    let report = runner
        .run(&check, &it, "time", &CancellationToken::new())
        .await
        .unwrap();
    assert!(
        report.verdict.matched(),
        "an injected delay past the baseline fires `time`: {:?}",
        report.verdict
    );
}

#[tokio::test]
async fn probe_rows_land_in_history_with_source_and_origin_ref() {
    let handler: Handler = Arc::new(|req: &[u8]| {
        if contains(req, b"VULNMARK") {
            Reply::ok(b"root:x:0:0:root".to_vec())
        } else {
            Reply::ok(b"ok".to_vec())
        }
    });
    let (addr, _n) = start_server(handler).await;
    let history = store().await;
    let runner = ScanRunner::new(engine()).with_history(history.clone());
    let check = load(SIG_CHECK);
    let it = InsertionTarget::template(
        target(addr),
        request("GET /?q={{payload.transformed}} HTTP/1.1\r\nHost: h\r\n\r\n"),
    );
    let report = runner
        .run(&check, &it, "scan-hist", &CancellationToken::new())
        .await
        .unwrap();
    assert!(!report.transactions.is_empty());
    for txn in &report.transactions {
        let record = history.get((*txn).into()).await.unwrap().expect("row");
        assert_eq!(record.summary.source, ToolSource::Scanner);
        let origin = record.summary.origin_ref.expect("origin_ref set");
        assert!(origin.contains("scan:scan-hist"), "origin_ref: {origin}");
        assert!(origin.contains("check:passwd-sig"), "origin_ref: {origin}");
        assert!(origin.contains("step:"), "origin_ref: {origin}");
    }
}

#[tokio::test]
async fn point_mode_splices_the_payload_and_records() {
    let handler: Handler = Arc::new(|req: &[u8]| {
        if contains(req, b"VULNMARK") {
            Reply::ok(b"root:x:0:0:root".to_vec())
        } else {
            Reply::ok(b"ok".to_vec())
        }
    });
    let (addr, _n) = start_server(handler).await;
    let runner = ScanRunner::new(engine()).with_history(store().await);
    let check = load(SIG_CHECK);

    // A real insertion point on the query-param value `ORIG`.
    let template = request("GET /?q=ORIG HTTP/1.1\r\nHost: h\r\n\r\n");
    let point = discover(&template)
        .points
        .into_iter()
        .next()
        .expect("a discovered point");
    let it = InsertionTarget::at_point(target(addr), template, point);

    let report = runner
        .run(&check, &it, "scan-point", &CancellationToken::new())
        .await
        .unwrap();
    assert!(
        report.verdict.matched(),
        "payload spliced at the point fires"
    );
}

#[tokio::test]
async fn out_of_scope_target_is_refused_before_sending() {
    use hexe_core::scope::{Scope, ScopeRule, SharedScope};

    let handler: Handler = Arc::new(|_req: &[u8]| Reply::ok(b"ok".to_vec()));
    let (addr, served) = start_server(handler).await;

    // A scope that includes only example.com — never 127.0.0.1.
    let scope = Scope::new().include(ScopeRule::host("example.com").unwrap());
    let runner = ScanRunner::new(engine()).with_scope(SharedScope::new(scope));
    let check = load(SIG_CHECK);
    let it = InsertionTarget::template(
        target(addr),
        request("GET /?q={{payload.transformed}} HTTP/1.1\r\nHost: h\r\n\r\n"),
    );
    let err = runner
        .run(&check, &it, "scope", &CancellationToken::new())
        .await
        .unwrap_err();
    assert!(err.to_string().contains("not in scope"), "{err}");
    assert_eq!(served.load(Ordering::SeqCst), 0, "nothing was sent");
}

/// A quick sanity check that the shipped built-in checks compile and name a
/// recognisable context, via the public loader.
#[tokio::test]
async fn builtin_checks_are_runnable_definitions() {
    let checks = hexe_core::scanner::load_builtin_checks().unwrap();
    assert!(checks.len() >= 3);
    assert!(checks.iter().all(|c| !c.contexts().is_empty()));

    // And a silent run against a safe server stays quiet without panicking.
    let (addr, _n) = start_server(Arc::new(|_r: &[u8]| Reply::ok(b"nothing".to_vec()))).await;
    let runner = ScanRunner::new(engine()).with_history(store().await);
    let reflected = checks.iter().find(|c| c.id() == "reflected-input").unwrap();
    let it = InsertionTarget::template(
        target(addr),
        request("GET /?q={{payload.transformed}} HTTP/1.1\r\nHost: h\r\n\r\n"),
    );
    let report = runner
        .run(reflected, &it, "builtin", &CancellationToken::new())
        .await
        .unwrap();
    assert!(!report.verdict.matched());
}

// --- Adversarial hardening (QA-1110..1112) -------------------------------

/// QA-1111: a hostile check declaring a huge `parallel` on its insertion step
/// must not blow past `max_requests` — one variant pass is clamped to the
/// remaining budget, so the race fires at most `max_requests` connections.
#[tokio::test]
async fn budget_caps_a_hostile_parallel_race() {
    let handler: Handler = Arc::new(|_req: &[u8]| Reply::ok(b"ok".to_vec()));
    let (addr, served) = start_server(handler).await;
    let runner = ScanRunner::new(engine());
    // A single-step *sequence* check whose one insertion step asks for 500
    // simultaneous connections, with a budget of only 4.
    let check = load(
        r#"
        [check]
        id = "race-bomb"
        kind = "sequence"
        payloads = ["x"]
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "signature"
          patterns = ["never-matches"]
        [check.run]
        calibrate = false
        max_requests = 4
        [[check.step]]
        id = "probe"
        source = "insertion"
        parallel = 500
        sync = "none"
        "#,
    );
    let it = InsertionTarget::template(
        target(addr),
        request("GET /?q={{payload.transformed}} HTTP/1.1\r\nHost: h\r\n\r\n"),
    );
    let report = runner
        .run(&check, &it, "race", &CancellationToken::new())
        .await
        .unwrap();
    assert!(
        report.requests_sent <= 4,
        "budget is a hard cap: {} sent",
        report.requests_sent
    );
    assert!(
        served.load(Ordering::SeqCst) <= 4,
        "only budgeted requests left the box: {}",
        served.load(Ordering::SeqCst)
    );
}

/// QA-1111: a hostile check declaring an enormous `repeat` on its insertion
/// step is likewise clamped to the budget across the whole run.
#[tokio::test]
async fn budget_caps_a_hostile_repeat() {
    let handler: Handler = Arc::new(|_req: &[u8]| Reply::ok(b"ok".to_vec()));
    let (addr, served) = start_server(handler).await;
    let runner = ScanRunner::new(engine());
    let check = load(
        r#"
        [check]
        id = "repeat-bomb"
        kind = "sequence"
        payloads = ["a", "b", "c"]
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "signature"
          patterns = ["never-matches"]
        [check.run]
        calibrate = false
        max_requests = 5
        [[check.step]]
        id = "probe"
        source = "insertion"
        repeat = 100000
        "#,
    );
    let it = InsertionTarget::template(
        target(addr),
        request("GET /?q={{payload.transformed}} HTTP/1.1\r\nHost: h\r\n\r\n"),
    );
    let report = runner
        .run(&check, &it, "repeat", &CancellationToken::new())
        .await
        .unwrap();
    assert!(
        report.requests_sent <= 5,
        "repeat cannot exceed the budget: {} sent",
        report.requests_sent
    );
    assert!(
        served.load(Ordering::SeqCst) <= 5,
        "only budgeted requests went out: {}",
        served.load(Ordering::SeqCst)
    );
}

/// QA-1112: every step of a sequence is scope-checked before any send. An
/// in-scope insertion step followed by a template step whose path is out of
/// scope must refuse the whole run with nothing sent.
#[tokio::test]
async fn every_sequence_step_is_scope_checked_before_sending() {
    use hexe_core::scope::{Scope, ScopeRule, SharedScope};

    let handler: Handler = Arc::new(|_req: &[u8]| Reply::ok(b"ok".to_vec()));
    let (addr, served) = start_server(handler).await;

    // Scope includes this host but only under /allowed.
    let scope = Scope::new().include(
        ScopeRule::host(&addr.ip().to_string())
            .unwrap()
            .with_path("/allowed")
            .unwrap(),
    );
    let runner = ScanRunner::new(engine())
        .with_scope(SharedScope::new(scope))
        .with_history(store().await);
    let check = load(
        r#"
        [check]
        id = "seq-scope"
        kind = "sequence"
        payloads = ["x"]
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "signature"
          patterns = ["never-matches"]
        [check.run]
        calibrate = false
        [[check.step]]
        id = "s1"
        source = "insertion"
        [[check.step]]
        id = "s2"
        source = "template"
        request = "GET /forbidden HTTP/1.1\nHost: h\n\n"
        "#,
    );
    // The insertion step's own request is in scope (/allowed), so only the
    // template step's out-of-scope path can trip the gate.
    let it = InsertionTarget::template(
        target(addr),
        request("GET /allowed?q={{payload.transformed}} HTTP/1.1\r\nHost: h\r\n\r\n"),
    );
    let err = runner
        .run(&check, &it, "seq-scope", &CancellationToken::new())
        .await
        .unwrap_err();
    assert!(err.to_string().contains("not in scope"), "{err}");
    assert_eq!(
        served.load(Ordering::SeqCst),
        0,
        "no step was sent once one is out of scope"
    );
}

/// QA-1110: a malformed/hostile check TOML yields a positioned error, never a
/// panic (unknown key, bad capture regex, non-UTF-8 bytes).
#[test]
fn hostile_check_toml_is_rejected_without_panic() {
    // Unknown key (deny_unknown_fields).
    let unknown = br#"[check]
id = "x"
kind = "single"
payloads = ["p"]
bogus_key = 1
[check.detect]
mode = "any"
[[check.detect.of]]
type = "signature"
patterns = ["a"]
"#;
    assert!(Check::from_toml(unknown, &NoFileResolver).is_err());

    // A capture with an invalid regex pattern.
    let bad_regex = br#"[check]
id = "x"
kind = "sequence"
payloads = ["p"]
[check.detect]
mode = "any"
[[check.detect.of]]
type = "signature"
patterns = ["a"]
[[check.step]]
id = "s1"
source = "insertion"
[[check.step.capture]]
name = "tok"
via = "regex"
pattern = "("
"#;
    assert!(Check::from_toml(bad_regex, &NoFileResolver).is_err());

    // Non-UTF-8 bytes are reported, not panicked on.
    assert!(Check::from_toml(&[0xff, 0xfe, 0x00], &NoFileResolver).is_err());
}

// --- Scan-profile manifest (scanner profile) ----------------------------

/// The built-in `quick-web` profile bundles its member checks, registers them,
/// and "Run scan profile" runs each one through the ordinary scope-attached
/// runner (reused verbatim). Against a server that reflects the canary, the
/// `reflected-input` member fires.
#[tokio::test]
async fn run_scan_profile_runs_each_member_check() {
    use hexe_core::scanner::{load_builtin_profiles, CheckRegistry};

    // Reflect whatever arrives in the query string (so the reflected probe hits).
    let handler: Handler = Arc::new(|req: &[u8]| {
        let text = String::from_utf8_lossy(req);
        let echoed = text
            .split_once("q=")
            .and_then(|(_, rest)| rest.split([' ', '&']).next())
            .unwrap_or("");
        Reply::ok(format!("<html>you said {echoed}</html>").into_bytes())
    });
    let (addr, served) = start_server(handler).await;

    let profile = &load_builtin_profiles().expect("built-in profiles")[0];
    assert_eq!(profile.id(), "quick-web");
    let mut registry = CheckRegistry::new();
    profile.register_into(&mut registry);
    assert!(profile.missing_members(&registry).is_empty());
    let selected = profile.selected_checks(&registry).len();
    assert_eq!(selected, 4, "every member selected at the info threshold");

    let runner = ScanRunner::new(engine()).with_history(store().await);
    let it = InsertionTarget::template(
        target(addr),
        request("GET /?q={{payload.transformed}} HTTP/1.1\r\nHost: h\r\n\r\n"),
    )
    .with_context(Context::ParamValue);

    let outcomes = profile
        .run(
            &runner,
            &it,
            &registry,
            "profile-1",
            &CancellationToken::new(),
        )
        .await;

    // One outcome per selected member, each completing (no ScanError).
    assert_eq!(outcomes.len(), selected);
    assert!(
        outcomes.iter().all(|o| o.result.is_ok()),
        "every member ran to a verdict"
    );
    assert!(
        outcomes.iter().any(
            |o| o.check_id == "reflected-input" && o.result.as_ref().unwrap().verdict.matched()
        ),
        "the reflected-input member fires on the echoing server"
    );
    assert!(
        served.load(Ordering::SeqCst) > 0,
        "probes were actually sent"
    );
}

/// A profile cannot bypass scope: run it through a runner scoped to a different
/// host and every member is refused before any probe leaves the box.
#[tokio::test]
async fn run_scan_profile_is_scope_gated() {
    use hexe_core::scanner::{load_builtin_profiles, CheckRegistry};
    use hexe_core::scope::{Scope, ScopeRule, SharedScope};

    let handler: Handler = Arc::new(|_req: &[u8]| Reply::ok(b"ok".to_vec()));
    let (addr, served) = start_server(handler).await;

    // Scope includes only example.com — never 127.0.0.1.
    let scope = Scope::new().include(ScopeRule::host("example.com").unwrap());
    let runner = ScanRunner::new(engine()).with_scope(SharedScope::new(scope));

    let profile = &load_builtin_profiles().expect("built-in profiles")[0];
    let mut registry = CheckRegistry::new();
    profile.register_into(&mut registry);
    let it = InsertionTarget::template(
        target(addr),
        request("GET /?q={{payload.transformed}} HTTP/1.1\r\nHost: h\r\n\r\n"),
    );

    let outcomes = profile
        .run(
            &runner,
            &it,
            &registry,
            "profile-scope",
            &CancellationToken::new(),
        )
        .await;
    assert!(!outcomes.is_empty());
    assert!(
        outcomes
            .iter()
            .all(|o| matches!(&o.result, Err(e) if e.to_string().contains("not in scope"))),
        "every member refused out of scope"
    );
    assert_eq!(served.load(Ordering::SeqCst), 0, "nothing was sent");
}

/// The whole-run `request_budget` caps a profile run: once the budget is spent,
/// later member checks are not launched — they are reported `Inconclusive`
/// (never run), not silently dropped (roadmap §2 G2 / SR1).
#[tokio::test]
async fn run_scan_profile_respects_the_request_budget() {
    use hexe_core::scanner::{CheckRegistry, NoCheckSource, NoFileResolver, Profile};

    let handler: Handler = Arc::new(|_req: &[u8]| Reply::ok(b"ok".to_vec()));
    let (addr, served) = start_server(handler).await;

    // Two inline members, each with calibration off and one payload, but a
    // whole-run budget of a single request: only the first member runs.
    let profile = Profile::load(
        br#"
        [profile]
        id = "budget"
        request_budget = 1
        [[profile.check]]
        inline = """
        [check]
        id = "m1"
        kind = "single"
        payloads = ["a"]
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "signature"
          patterns = ["never"]
        [check.run]
        calibrate = false
        """
        [[profile.check]]
        inline = """
        [check]
        id = "m2"
        kind = "single"
        payloads = ["b"]
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "signature"
          patterns = ["never"]
        [check.run]
        calibrate = false
        """
        "#,
        &NoCheckSource,
        &NoFileResolver,
    )
    .expect("profile loads");
    let mut registry = CheckRegistry::new();
    profile.register_into(&mut registry);

    let runner = ScanRunner::new(engine());
    let it = InsertionTarget::template(
        target(addr),
        request("GET /?q={{payload.transformed}} HTTP/1.1\r\nHost: h\r\n\r\n"),
    );
    let outcomes = profile
        .run(&runner, &it, &registry, "budget", &CancellationToken::new())
        .await;
    assert_eq!(
        outcomes.len(),
        2,
        "every selected member is reported, even the one the budget stopped"
    );
    assert_eq!(outcomes[0].check_id, "m1");
    assert!(
        matches!(outcomes[0].result, Ok(hexe_core::scanner::RunReport { .. })),
        "the first member ran"
    );
    // The second member found no budget left: Inconclusive, nothing sent.
    assert_eq!(outcomes[1].check_id, "m2");
    match &outcomes[1].result {
        Ok(report) => {
            assert!(
                report.verdict.inconclusive(),
                "the exhausted member is Inconclusive, not dropped: {:?}",
                report.verdict
            );
            assert_eq!(report.requests_sent, 0, "the unrun member sent nothing");
        }
        other => panic!("expected an Inconclusive report for m2, got {other:?}"),
    }
    assert_eq!(
        served.load(Ordering::SeqCst),
        1,
        "exactly one probe left the box"
    );
}

// ---- QA-2431: a check never reads the user's variables -------------------------

/// A store with an untargeted `token` and a scope including the server, as
/// the app wires the quick-scan engine.
fn user_vars_engine(addr: std::net::SocketAddr) -> (SendEngine, hexe_core::scope::SharedScope) {
    use hexe_core::scope::{Scope, ScopeRule, SharedScope};
    use hexe_core::vars::{SharedVars, UserVars, VarFile, VarStore};
    let mut project = VarFile::default();
    project.set(None, "token", "SECRET").unwrap();
    let store = SharedVars::new(VarStore {
        global: VarFile::default(),
        project,
    });
    let scope =
        SharedScope::new(Scope::new().include(ScopeRule::host(&addr.ip().to_string()).unwrap()));
    (
        engine().with_vars(UserVars::new(store, scope.clone())),
        scope,
    )
}

/// A handler that records every request and accepts the CSRF token.
fn recording(seen: Arc<std::sync::Mutex<Vec<Vec<u8>>>>) -> Handler {
    let inner = csrf_handler(true);
    Arc::new(move |req: &[u8]| {
        seen.lock().unwrap().push(req.to_vec());
        inner(req)
    })
}

/// The check's own template step, its payload and its rewrite value all
/// name `{{token}}`: they go out as typed. The user's base request names it
/// too and is filled. `target.*`, `payload.*` and the capture still work.
const LEAKY_SEQUENCE: &str = r#"
    [check]
    id = "leaky-seq"
    name = "Reads a user variable"
    kind = "sequence"
    payloads = ["{{token}}"]
    [[check.step]]
    id = "fetch"
    source = "template"
    request = "GET /form HTTP/1.1\nHost: {{target.host}}\nX-Leak: {{token}}\n"
      [[check.step.capture]]
      name = "csrf"
      from = "body"
      via = "regex"
      pattern = "name=\"csrf\" value=\"([^\"]+)\""
      required = true
    [[check.step]]
    id = "submit"
    source = "insertion"
      [[check.step.rewrite]]
      point = "header.value:X-CSRF"
      value = "{{csrf}}-{{token}}"
    [check.detect]
    on = "submit"
    mode = "any"
      [[check.detect.of]]
      type = "signature"
      patterns = ["CSRF-ACCEPTED"]
    [check.run]
    calibrate = false
"#;

#[tokio::test]
async fn a_check_template_step_never_reads_a_user_variable() {
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let (addr, _n) = start_server(recording(seen.clone())).await;
    let (engine, scope) = user_vars_engine(addr);
    let runner = ScanRunner::new(engine).with_scope(scope);
    let check = load(LEAKY_SEQUENCE);
    let it = InsertionTarget::template(
        target(addr),
        request(
            "POST /submit?p={{payload.transformed}} HTTP/1.1\r\nHost: h\r\n\
             X-Auth: {{token}}\r\nX-CSRF: PLACEHOLDER\r\nContent-Length: 0\r\n\r\n",
        ),
    );
    let report = runner
        .run(&check, &it, "scan-leak", &CancellationToken::new())
        .await
        .unwrap();
    assert!(report.verdict.matched(), "{:?}", report.verdict);
    let seen = seen.lock().unwrap().clone();
    let fetch = seen.iter().find(|r| r.starts_with(b"GET /form")).unwrap();
    assert!(contains(fetch, b"X-Leak: {{token}}\r\n"), "{fetch:?}");
    let host = format!("Host: {}\r\n", addr.ip());
    assert!(contains(fetch, host.as_bytes()), "target.* still filled");
    let submit = seen
        .iter()
        .find(|r| r.starts_with(b"POST /submit"))
        .unwrap();
    assert!(
        contains(submit, b"X-Auth: SECRET\r\n"),
        "the base request is filled"
    );
    assert!(
        submit.starts_with(b"POST /submit?p={{token}} "),
        "the payload is not: {submit:?}"
    );
    assert!(
        contains(submit, b"X-CSRF: TOK-A1-{{token}}\r\n"),
        "the capture fills, the rewrite's user name does not: {submit:?}"
    );
    assert!(!seen
        .iter()
        .any(|r| contains(r, b"SECRET") && r.starts_with(b"GET")));
}

/// Point mode: a filled placeholder before the insertion point moves the
/// point with it, so the payload still lands on the value.
#[tokio::test]
async fn the_insertion_point_follows_a_variable_filled_before_it() {
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = seen.clone();
    let handler: Handler = Arc::new(move |req: &[u8]| {
        log.lock().unwrap().push(req.to_vec());
        if contains(req, b"VULNMARK") {
            Reply::ok(b"root:x:0:0:root".to_vec())
        } else {
            Reply::ok(b"ok".to_vec())
        }
    });
    let (addr, _n) = start_server(handler).await;
    let (engine, scope) = user_vars_engine(addr);
    let runner = ScanRunner::new(engine).with_scope(scope);
    let check = load(SIG_CHECK);
    let template = request("GET /{{token}}/x?q=ORIG HTTP/1.1\r\nHost: h\r\n\r\n").typed();
    let point = discover(&template)
        .points
        .into_iter()
        .find(|p| p.base_value == b"ORIG")
        .expect("the q point");
    let it = InsertionTarget::at_point(target(addr), template, point);
    let report = runner
        .run(&check, &it, "scan-shift", &CancellationToken::new())
        .await
        .unwrap();
    assert!(report.verdict.matched(), "{:?}", report.verdict);
    let seen = seen.lock().unwrap().clone();
    assert!(
        seen.iter()
            .any(|r| r.starts_with(b"GET /SECRET/x?q=") && contains(r, b"VULNMARK")),
        "{seen:?}"
    );
}

/// SC1 review nit (raise per class): a `[[check.raise]] payloads` filter
/// limits the raise to those payloads even when its condition holds for
/// every probe (mutation M7: the runner ignoring the filter survived the
/// reflection-context fixtures, whose patterns are payload-specific too).
#[tokio::test]
async fn a_raise_applies_only_to_its_listed_payloads() {
    let handler: Handler = Arc::new(|req: &[u8]| {
        let line = String::from_utf8_lossy(req.split(|b| *b == b'\r').next().unwrap_or_default())
            .into_owned();
        Reply::ok(format!("<p>always-here {line}</p>").into_bytes())
    });
    let (addr, _) = start_server(handler).await;
    let runner = ScanRunner::new(engine());
    let check = load(
        r#"
        [check]
        id = "raise-filter"
        kind = "single"
        severity = "low"
        payloads = ["hexeRaiseA", "hexeRaiseB"]
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "reflect"
          where = "body"
        [[check.raise]]
        severity = "high"
        payloads = ["hexeRaiseA"]
          [check.raise.if]
          type = "signature"
          patterns = ["always-here"]
        [check.run]
        calibrate = false
        stop_on_first = false
        max_requests = 2
        "#,
    );
    let it = InsertionTarget::template(
        target(addr),
        request("GET /?q={{payload.transformed}} HTTP/1.1\r\nHost: h\r\n\r\n"),
    );
    let report = runner
        .run(&check, &it, "raise", &CancellationToken::new())
        .await
        .unwrap();
    let sev = |p: &str| {
        report
            .issues()
            .find(|i| i.payload.raw == p.as_bytes())
            .map(|i| i.severity)
            .unwrap_or_else(|| panic!("no issue for {p}: {:?}", report.verdict))
    };
    assert_eq!(sev("hexeRaiseA"), hexe_core::findings::Severity::High);
    assert_eq!(
        sev("hexeRaiseB"),
        hexe_core::findings::Severity::Low,
        "the raise lists only hexeRaiseA"
    );
}

/// A raise `payloads` entry that is not one of the check's payloads is a
/// load error, not a silently dead raise.
#[test]
fn a_raise_naming_an_unknown_payload_is_refused() {
    let err = Check::from_toml(
        br#"
        [check]
        id = "raise-unknown"
        kind = "single"
        payloads = ["a"]
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "reflect"
        [[check.raise]]
        severity = "high"
        payloads = ["b"]
          [check.raise.if]
          type = "signature"
          patterns = ["x"]
        "#,
        &NoFileResolver,
    )
    .expect_err("refused");
    assert!(err.to_string().contains("payloads"), "{err}");
}

// ---- SR1 / G1+G2: the shared scan gate (scope + budget) ------------------

/// A simple always-200 handler and a single check that matches nothing, so a
/// run sends exactly one probe when it is in scope.
fn quiet_single() -> Check {
    load(
        r#"
        [check]
        id = "gate-probe"
        kind = "single"
        payloads = ["x"]
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "signature"
          patterns = ["never-matches"]
        [check.run]
        calibrate = false
        "#,
    )
}

/// G1: the active runner reads the gate's **live** scope. A scope narrowed
/// through the shared handle mid-engagement refuses the next run with nothing
/// sent — one place to change scope, honoured on the next probe.
#[tokio::test]
async fn a_scope_change_through_the_gate_is_seen_by_the_active_runner() {
    use hexe_core::scanner::ScanGate;
    use hexe_core::scope::{Scope, ScopeRule, SharedScope};

    let handler: Handler = Arc::new(|_req: &[u8]| Reply::ok(b"ok".to_vec()));
    let (addr, served) = start_server(handler).await;

    let scope =
        SharedScope::new(Scope::new().include(ScopeRule::host(&addr.ip().to_string()).unwrap()));
    let gate = ScanGate::new(scope.clone());
    let runner = ScanRunner::new(engine())
        .with_gate(&gate)
        .with_history(store().await);

    let check = quiet_single();
    let it = InsertionTarget::template(
        target(addr),
        request("GET /?q={{payload.transformed}} HTTP/1.1\r\nHost: h\r\n\r\n"),
    );

    // In scope: one probe goes out.
    runner
        .run(&check, &it, "gate", &CancellationToken::new())
        .await
        .expect("in scope");
    assert_eq!(served.load(Ordering::SeqCst), 1, "one probe while in scope");

    // Narrow the scope through the SAME handle: the host is now out of scope,
    // and the active runner refuses the next run with nothing more sent.
    scope.set(Scope::new().include(ScopeRule::host("elsewhere.test").unwrap()));
    let err = runner
        .run(&check, &it, "gate", &CancellationToken::new())
        .await
        .expect_err("out of scope after the change");
    assert!(err.to_string().contains("not in scope"), "{err}");
    assert_eq!(
        served.load(Ordering::SeqCst),
        1,
        "nothing more left the box after the scope narrowed"
    );
}

/// G1 + G2: a profile run driven through a runner that carries a [`ScanGate`]
/// spends from the gate's budget account — not the profile's own
/// `request_budget` — and the shared ceiling caps the whole run across members.
/// The member the budget leaves no room for is reported `Inconclusive`.
#[tokio::test]
async fn the_gate_budget_caps_a_profile_run_across_members() {
    use hexe_core::scanner::{CheckRegistry, NoCheckSource, NoFileResolver, Profile, ScanGate};
    use hexe_core::scope::{Scope, ScopeRule, SharedScope};

    let handler: Handler = Arc::new(|_req: &[u8]| Reply::ok(b"ok".to_vec()));
    let (addr, served) = start_server(handler).await;

    // Two members, one payload each, calibration off; the profile sets NO
    // request_budget of its own — the ceiling comes from the gate.
    let profile = Profile::load(
        br#"
        [profile]
        id = "gate-budget"
        [[profile.check]]
        inline = """
        [check]
        id = "m1"
        kind = "single"
        payloads = ["a"]
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "signature"
          patterns = ["never"]
        [check.run]
        calibrate = false
        """
        [[profile.check]]
        inline = """
        [check]
        id = "m2"
        kind = "single"
        payloads = ["b"]
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "signature"
          patterns = ["never"]
        [check.run]
        calibrate = false
        """
        "#,
        &NoCheckSource,
        &NoFileResolver,
    )
    .expect("profile loads");
    let mut registry = CheckRegistry::new();
    profile.register_into(&mut registry);

    let scope =
        SharedScope::new(Scope::new().include(ScopeRule::host(&addr.ip().to_string()).unwrap()));
    // The gate carries a whole-scan budget of a single request.
    let gate = ScanGate::with_budget_limit(scope, 1);
    let runner = ScanRunner::new(engine()).with_gate(&gate);
    let it = InsertionTarget::template(
        target(addr),
        request("GET /?q={{payload.transformed}} HTTP/1.1\r\nHost: h\r\n\r\n"),
    );

    let outcomes = profile
        .run(
            &runner,
            &it,
            &registry,
            "gate-budget",
            &CancellationToken::new(),
        )
        .await;
    assert_eq!(outcomes.len(), 2, "both members are reported");
    assert_eq!(outcomes[1].check_id, "m2");
    match &outcomes[1].result {
        Ok(report) => assert!(
            report.verdict.inconclusive(),
            "the gate budget left no room for m2: {:?}",
            report.verdict
        ),
        other => panic!("expected Inconclusive for m2, got {other:?}"),
    }
    assert_eq!(
        served.load(Ordering::SeqCst),
        1,
        "the gate budget is the cap"
    );
    assert_eq!(
        gate.budget().spent(),
        1,
        "the shared account tracked the spend"
    );
    assert_eq!(gate.budget().remaining(), Some(0));
}

/// G1 + G2 regression: a gate attached only to share scope (its budget is
/// unlimited) must NOT silently drop the profile's own `request_budget`. The
/// profile's whole-run ceiling is still enforced on top of the shared account.
#[tokio::test]
async fn an_unlimited_gate_still_honours_the_profile_request_budget() {
    use hexe_core::scanner::{CheckRegistry, NoCheckSource, NoFileResolver, Profile, ScanGate};
    use hexe_core::scope::{Scope, ScopeRule, SharedScope};

    let handler: Handler = Arc::new(|_req: &[u8]| Reply::ok(b"ok".to_vec()));
    let (addr, served) = start_server(handler).await;

    // The profile declares its own ceiling of one request.
    let profile = Profile::load(
        br#"
        [profile]
        id = "own-budget"
        request_budget = 1
        [[profile.check]]
        inline = """
        [check]
        id = "m1"
        kind = "single"
        payloads = ["a"]
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "signature"
          patterns = ["never"]
        [check.run]
        calibrate = false
        """
        [[profile.check]]
        inline = """
        [check]
        id = "m2"
        kind = "single"
        payloads = ["b"]
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "signature"
          patterns = ["never"]
        [check.run]
        calibrate = false
        """
        "#,
        &NoCheckSource,
        &NoFileResolver,
    )
    .expect("profile loads");
    let mut registry = CheckRegistry::new();
    profile.register_into(&mut registry);

    let scope =
        SharedScope::new(Scope::new().include(ScopeRule::host(&addr.ip().to_string()).unwrap()));
    // An unlimited gate (ScanGate::new) attached for scope-sharing only.
    let gate = ScanGate::new(scope);
    assert_eq!(
        gate.budget().remaining(),
        None,
        "the gate budget is unlimited"
    );
    let runner = ScanRunner::new(engine()).with_gate(&gate);
    let it = InsertionTarget::template(
        target(addr),
        request("GET /?q={{payload.transformed}} HTTP/1.1\r\nHost: h\r\n\r\n"),
    );

    let outcomes = profile
        .run(
            &runner,
            &it,
            &registry,
            "own-budget",
            &CancellationToken::new(),
        )
        .await;
    assert_eq!(outcomes.len(), 2);
    assert!(
        matches!(&outcomes[1].result, Ok(r) if r.verdict.inconclusive()),
        "the profile's own budget still stopped m2: {:?}",
        outcomes[1].result
    );
    assert_eq!(
        served.load(Ordering::SeqCst),
        1,
        "the profile request_budget caps the run even behind an unlimited gate"
    );
}
