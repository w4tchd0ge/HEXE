//! Fixture tests for the shipped (Tier A) built-in checks, against local
//! handlers on 127.0.0.1 only. Each check gets the three fixtures the check bar
//! asks for: one where it must fire, one where it must stay quiet, and one that
//! stays quiet on a page with per-request junk. Checks run in **point mode** at
//! points the real discovery emits, so the point encodings are exercised too.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

use hexe_core::http::HttpMessage;
use hexe_core::insertion::{discover_with, DiscoverOptions, InsertionPoint};
use hexe_core::net::{Client, ClientConfig, Scheme, Target};
use hexe_core::scanner::{
    Check, CheckRegistry, InsertionTarget, NoFileResolver, RunReport, ScanRunner, Verdict,
};
use hexe_core::send::SendEngine;

/// How the fixture server answers one request.
struct Reply {
    status: u16,
    headers: Vec<(&'static str, String)>,
    body: Vec<u8>,
    delay: Duration,
}

impl Reply {
    fn new(status: u16, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: body.into(),
            delay: Duration::ZERO,
        }
    }

    fn ok(body: impl Into<Vec<u8>>) -> Self {
        Self::new(200, body)
    }

    fn header(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.headers.push((name, value.into()));
        self
    }
}

type Handler = Arc<dyn Fn(&[u8]) -> Reply + Send + Sync>;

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
            tokio::spawn(handle_conn(stream, handler.clone(), srv_count.clone()));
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
                Ok(0) | Err(_) => return,
                Ok(n) => buf.extend_from_slice(&tmp[..n]),
            }
        };
        let clen = header_value(&buf[..head_end], "content-length")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0usize);
        while buf.len() < head_end + clen {
            let mut tmp = [0u8; 4096];
            match stream.read(&mut tmp).await {
                Ok(0) => break,
                Ok(n) => buf.extend_from_slice(&tmp[..n]),
                Err(_) => return,
            }
        }
        let end = (head_end + clen).min(buf.len());
        let request = buf[..end].to_vec();
        buf.drain(..end);
        count.fetch_add(1, Ordering::SeqCst);

        let reply = handler(&request);
        if !reply.delay.is_zero() {
            tokio::time::sleep(reply.delay).await;
        }
        let mut head = format!(
            "HTTP/1.1 {} X\r\nContent-Length: {}\r\nContent-Type: text/html\r\n",
            reply.status,
            reply.body.len()
        );
        for (name, value) in &reply.headers {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
        head.push_str("\r\n");
        if stream.write_all(head.as_bytes()).await.is_err()
            || stream.write_all(&reply.body).await.is_err()
        {
            return;
        }
        let _ = stream.flush().await;
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    find(hay, needle).is_some()
}

/// A request header's value (trimmed), case-insensitive name.
fn header_value(head: &[u8], name: &str) -> Option<String> {
    let text = String::from_utf8_lossy(head);
    text.split("\r\n").skip(1).find_map(|line| {
        let (n, v) = line.split_once(':')?;
        n.eq_ignore_ascii_case(name).then(|| v.trim().to_owned())
    })
}

/// The percent-decoded value of query parameter `name` (`+` → space).
fn query(req: &[u8], name: &str) -> Option<String> {
    let line_end = find(req, b"\r\n")?;
    let line = String::from_utf8_lossy(&req[..line_end]).into_owned();
    let target = line.split(' ').nth(1)?;
    let (_, qs) = target.split_once('?')?;
    qs.split('&').find_map(|pair| {
        let (n, v) = pair.split_once('=').unwrap_or((pair, ""));
        (n == name).then(|| percent_decode(v))
    })
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
                if let Ok(b) = u8::from_str_radix(hex, 16) {
                    out.push(b);
                    i += 3;
                    continue;
                }
                out.push(b'%');
                i += 1;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Entity-encodes everything but ASCII alphanumerics (a correctly encoding
/// sink).
fn html_encode(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_string()
            } else {
                format!("&#{};", c as u32)
            }
        })
        .collect()
}

/// A page with fresh per-request junk of varying length and no echo.
fn junk_page(seq: &AtomicUsize, extra: &str) -> Vec<u8> {
    let n = seq.fetch_add(1, Ordering::SeqCst);
    let mix = n.wrapping_mul(2_654_435_761) ^ 0x9e37_79b9;
    let mut body = format!("<html>token={mix:x} {extra} ").into_bytes();
    body.extend(std::iter::repeat_n(b'.', 24 + (mix % 48)));
    body.extend_from_slice(b"</html>");
    body
}

fn junk_handler(extra: &'static str) -> Handler {
    let seq = Arc::new(AtomicUsize::new(0));
    Arc::new(move |_req: &[u8]| Reply::ok(junk_page(&seq, extra)))
}

fn target(addr: std::net::SocketAddr) -> Target {
    Target::new(Scheme::Http, addr.ip().to_string(), addr.port())
}

fn builtin(id: &str) -> Check {
    CheckRegistry::builtin()
        .expect("built-ins load")
        .get(id)
        .cloned()
        .unwrap_or_else(|| panic!("no built-in check `{id}`"))
}

/// The point named `name` among the points the scanner reveal discovers.
fn point(msg: &HttpMessage, name: &str) -> InsertionPoint {
    discover_with(
        msg,
        DiscoverOptions {
            headers: true,
            host: true,
            structural: false,
        },
    )
    .points
    .into_iter()
    .find(|p| p.name == name)
    .unwrap_or_else(|| panic!("no point named `{name}`"))
}

const GET_Q: &str = "GET /page?q=hello HTTP/1.1\r\nHost: h\r\nX-Forwarded-Host: front\r\n\r\n";

/// Runs `check` at the point named `name` of `raw` against `handler`, after
/// asserting the dropdown join offers the check there.
async fn run_at(check: &Check, raw: &str, name: &str, handler: Handler) -> RunReport {
    let (addr, _n) = start_server(handler).await;
    let msg = HttpMessage::request(raw.as_bytes().to_vec());
    let point = point(&msg, name);
    let registry = CheckRegistry::builtin().unwrap();
    if registry.get(check.id()).is_some() {
        assert!(
            registry
                .checks_for_point(&point)
                .iter()
                .any(|c| c.id() == check.id()),
            "`{}` is not offered at {}",
            check.id(),
            point.context.taxonomy()
        );
    }
    let runner = ScanRunner::new(SendEngine::new(
        Client::new(ClientConfig::default()).unwrap(),
    ));
    let it = InsertionTarget::at_point(target(addr), msg, point);
    runner
        .run(check, &it, "fixture", &CancellationToken::new())
        .await
        .unwrap()
}

fn payload_of(report: &RunReport) -> String {
    let issue = report.issue().expect("an issue");
    String::from_utf8_lossy(&issue.payload.raw).into_owned()
}

fn assert_quiet(report: &RunReport, why: &str) {
    assert_eq!(report.verdict, Verdict::NotMatched, "{why}");
}

// --- reflection-context -------------------------------------------------

#[tokio::test]
async fn reflection_context_reports_the_most_serious_surviving_class() {
    let check = builtin("reflection-context");
    // Echoes the value raw: the first (most serious) class is reported.
    let raw_echo: Handler =
        Arc::new(|req| Reply::ok(format!("<p>{}</p>", query(req, "q").unwrap_or_default())));
    let report = run_at(&check, GET_Q, "q", raw_echo).await;
    assert_eq!(payload_of(&report), "hexeRfx7Ctx<>");
    // E12: every surviving class is its own issue, most serious first.
    assert_eq!(report.issues().count(), check.payloads().len());
    assert_eq!(report.more_issues.len(), check.payloads().len() - 1);

    // Encodes tag delimiters and double quotes but lets `'` through.
    let partial: Handler = Arc::new(|req| {
        let v = query(req, "q").unwrap_or_default();
        let v = v
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;");
        Reply::ok(format!("<p>{v}</p>"))
    });
    let report = run_at(&check, GET_Q, "q", partial).await;
    assert_eq!(payload_of(&report), "hexeRfx7Ctx'");
    let classes: Vec<String> = report
        .issues()
        .map(|i| String::from_utf8_lossy(&i.payload.raw).into_owned())
        .collect();
    assert!(
        !classes
            .iter()
            .any(|c| c.ends_with("<>") || c.ends_with('"')),
        "{classes:?}"
    );
}

#[tokio::test]
async fn reflection_context_is_quiet_when_encoded_or_not_echoed() {
    let check = builtin("reflection-context");
    let encoded: Handler = Arc::new(|req| {
        Reply::ok(format!(
            "<p>{}</p>",
            html_encode(&query(req, "q").unwrap_or_default())
        ))
    });
    assert_quiet(
        &run_at(&check, GET_Q, "q", encoded).await,
        "an encoding sink",
    );
    assert_quiet(
        &run_at(&check, GET_Q, "q", junk_handler("")).await,
        "a junk page with no echo",
    );
}

// --- header-reflection --------------------------------------------------

#[tokio::test]
async fn header_reflection_fires_only_on_a_header_echo() {
    let check = builtin("header-reflection");
    let in_header: Handler =
        Arc::new(|req| Reply::ok("ok").header("X-Trace", query(req, "q").unwrap_or_default()));
    assert!(run_at(&check, GET_Q, "q", in_header)
        .await
        .verdict
        .matched());

    let in_body: Handler =
        Arc::new(|req| Reply::ok(format!("<p>{}</p>", query(req, "q").unwrap_or_default())));
    assert_quiet(
        &run_at(&check, GET_Q, "q", in_body).await,
        "a body-only echo",
    );
    assert_quiet(
        &run_at(&check, GET_Q, "q", junk_handler("")).await,
        "a junk page",
    );
}

// --- open-redirect ------------------------------------------------------

#[tokio::test]
async fn open_redirect_fires_on_a_location_naming_the_marker_host() {
    let check = builtin("open-redirect");
    let redirect: Handler =
        Arc::new(|req| Reply::new(302, "").header("Location", query(req, "q").unwrap_or_default()));
    let report = run_at(&check, GET_Q, "q", redirect).await;
    assert_eq!(payload_of(&report), "https://hexe-redirect-probe.example/");
    // The first payload matched: one probe, no calibration.
    assert_eq!(report.requests_sent, 1);
}

#[tokio::test]
async fn open_redirect_is_quiet_on_same_site_redirects_and_plain_echoes() {
    let check = builtin("open-redirect");
    // A same-site redirect that merely carries the value along.
    let same_site: Handler = Arc::new(|req| {
        let v = query(req, "q").unwrap_or_default();
        Reply::new(302, "").header("Location", format!("/login?next={v}"))
    });
    assert_quiet(
        &run_at(&check, GET_Q, "q", same_site).await,
        "a same-site redirect",
    );
    // A 200 that prints the URL (even in a Location-looking body line).
    let echo: Handler = Arc::new(|req| {
        let v = query(req, "q").unwrap_or_default();
        Reply::ok(format!("Location: {v}\n<a href=\"{v}\">go</a>"))
    });
    assert_quiet(&run_at(&check, GET_Q, "q", echo).await, "a 200 echo");
    assert_quiet(
        &run_at(&check, GET_Q, "q", junk_handler("")).await,
        "a junk page",
    );
}

// --- error-dialect family -----------------------------------------------

/// Answers with `error` (a 500) when the value contains `trigger`.
fn dialect_handler(trigger: &'static str, error: &'static str) -> Handler {
    Arc::new(move |req| {
        let v = query(req, "q").unwrap_or_default();
        if v.contains(trigger) {
            Reply::new(500, format!("<h1>Error</h1><pre>{error}</pre>"))
        } else {
            Reply::ok("<html><body>Results for your search: none</body></html>")
        }
    })
}

#[tokio::test]
async fn error_dialects_fire_on_their_error_text() {
    let cases: [(&str, &str, &str); 4] = [
        (
            "error-dialect-sql",
            "'",
            "You have an error in your SQL syntax; check the manual near ''' at line 1",
        ),
        (
            "error-dialect-template",
            "{{",
            "jinja2.exceptions.TemplateSyntaxError: unexpected end of template",
        ),
        (
            "error-dialect-xml",
            "<",
            "org.xml.sax.SAXParseException; lineNumber: 1; content is not allowed",
        ),
        (
            "error-dialect-stacktrace",
            "'",
            "Traceback (most recent call last):\n  File \"/srv/app/views.py\", line 12",
        ),
    ];
    for (id, trigger, error) in cases {
        let report = run_at(&builtin(id), GET_Q, "q", dialect_handler(trigger, error)).await;
        assert!(report.verdict.matched(), "{id}: {:?}", report.verdict);
        assert!(report.calibrated, "{id} calibrates");
    }
}

#[tokio::test]
async fn error_dialect_is_quiet_on_a_page_that_always_quotes_the_error() {
    let check = builtin("error-dialect-sql");
    // A help page quoting the error text for every request (limit L11): the
    // signature matches, the calibrated `diff` does not.
    let help: Handler = Arc::new(|_req| {
        Reply::ok("<p>If you see \"You have an error in your SQL syntax\", contact support.</p>")
    });
    assert_quiet(
        &run_at(&check, GET_Q, "q", help).await,
        "a static help page",
    );
    // The same, on a page with per-request junk.
    assert_quiet(
        &run_at(
            &check,
            GET_Q,
            "q",
            junk_handler("You have an error in your SQL syntax"),
        )
        .await,
        "a junk page quoting the error",
    );
    // And a clean application.
    assert_quiet(
        &run_at(&check, GET_Q, "q", dialect_handler("\u{0}never", "")).await,
        "no error at all",
    );
}

// --- path-traversal (template) ------------------------------------------

#[tokio::test]
async fn path_traversal_template_fires_on_file_content_and_is_quiet_otherwise() {
    let check = builtin("path-traversal");
    let vulnerable: Handler = Arc::new(|req| {
        if query(req, "q").is_some_and(|v| v.contains("hexeTRAVERSAL_SHAPE_UNIX")) {
            Reply::ok("root:x:0:0:root:/root:/bin/bash\ndaemon:x:1:1:daemon:/usr/sbin:/bin/sh\n")
        } else {
            Reply::ok("<html>document not found</html>")
        }
    });
    assert!(run_at(&check, GET_Q, "q", vulnerable)
        .await
        .verdict
        .matched());

    // A page that always shows a passwd-looking sample (documentation).
    let docs: Handler = Arc::new(|_req| Reply::ok("example: root:x:0:0:root:/root:/bin/bash"));
    assert_quiet(&run_at(&check, GET_Q, "q", docs).await, "a static sample");
    assert_quiet(
        &run_at(&check, GET_Q, "q", junk_handler("")).await,
        "a junk page",
    );
}

// --- json-type-confusion ------------------------------------------------

const POST_JSON: &str = "POST /api HTTP/1.1\r\nHost: h\r\nContent-Type: application/json\r\n\
    Content-Length: 27\r\n\r\n{\"age\": 30, \"name\": \"hexe\"}";

/// The raw text of the `age` member's value.
fn age_value(req: &[u8]) -> String {
    let body = find(req, b"\r\n\r\n").map_or(&[][..], |p| &req[p + 4..]);
    let text = String::from_utf8_lossy(body).into_owned();
    let after = text.split_once("\"age\": ").map_or("", |(_, rest)| rest);
    after
        .split_once(", \"name\"")
        .map_or(after, |(v, _)| v)
        .to_owned()
}

#[tokio::test]
async fn json_type_confusion_fires_when_a_wrong_type_crashes() {
    let check = builtin("json-type-confusion");
    // Numbers are fine, unparsable input is a clean 400, another JSON *type*
    // is an unhandled 500.
    let crashing: Handler = Arc::new(|req| {
        let v = age_value(req);
        if v.parse::<f64>().is_ok() && !v.contains('.') {
            Reply::ok("{\"ok\":true}")
        } else if v.starts_with('"') || v == "[]" || v == "{}" || v == "null" || v == "true" {
            Reply::new(500, "Internal Server Error")
        } else {
            Reply::new(400, "{\"error\":\"invalid JSON\"}")
        }
    });
    let report = run_at(&check, POST_JSON, "age", crashing).await;
    assert_eq!(payload_of(&report), "\"hexe\"");
}

#[tokio::test]
async fn json_type_confusion_is_quiet_on_clean_validation() {
    let check = builtin("json-type-confusion");
    let validating: Handler = Arc::new(|req| {
        let v = age_value(req);
        if v.parse::<u32>().is_ok() {
            Reply::ok("{\"ok\":true}")
        } else {
            Reply::new(400, "{\"error\":\"age must be a number\"}")
        }
    });
    assert_quiet(
        &run_at(&check, POST_JSON, "age", validating).await,
        "a validating API",
    );
    // An endpoint that is a 500 for everything, bad input included: the status
    // is part of the control distribution.
    let broken: Handler = Arc::new(|req| {
        if age_value(req) == "30" {
            Reply::ok("{\"ok\":true}")
        } else {
            Reply::new(500, "Internal Server Error")
        }
    });
    assert_quiet(
        &run_at(&check, POST_JSON, "age", broken).await,
        "500 for any bad input",
    );
    assert_quiet(
        &run_at(&check, POST_JSON, "age", junk_handler("")).await,
        "a junk page",
    );
}

// --- cache-key-candidate ------------------------------------------------

#[tokio::test]
async fn cache_key_candidate_needs_both_reflection_and_cache_indicators() {
    let check = builtin("cache-key-candidate");
    let echo = |req: &[u8]| {
        format!(
            "<link href=\"//{}/app.css\">",
            header_value(req, "x-forwarded-host").unwrap_or_default()
        )
    };
    let cacheable: Handler =
        Arc::new(move |req| Reply::ok(echo(req)).header("Cache-Control", "public, max-age=600"));
    assert!(run_at(&check, GET_Q, "X-Forwarded-Host", cacheable)
        .await
        .verdict
        .matched());

    let uncacheable: Handler =
        Arc::new(move |req| Reply::ok(echo(req)).header("Cache-Control", "no-store, max-age=0"));
    assert_quiet(
        &run_at(&check, GET_Q, "X-Forwarded-Host", uncacheable).await,
        "reflected but not cacheable",
    );

    let seq = Arc::new(AtomicUsize::new(0));
    let no_echo: Handler = Arc::new(move |_req| Reply::ok(junk_page(&seq, "")).header("Age", "12"));
    assert_quiet(
        &run_at(&check, GET_Q, "X-Forwarded-Host", no_echo).await,
        "cacheable junk page without reflection",
    );
}

// --- boundary-input -----------------------------------------------------

#[tokio::test]
async fn boundary_input_fires_on_an_unhandled_server_error() {
    let check = builtin("boundary-input");
    let fragile: Handler = Arc::new(|req| {
        let v = query(req, "q").unwrap_or_default();
        if v.len() > 1000 {
            Reply::new(500, "Internal Server Error")
        } else {
            Reply::ok("ok")
        }
    });
    let report = run_at(&check, GET_Q, "q", fragile).await;
    assert_eq!(payload_of(&report).len(), 2048);
}

#[tokio::test]
async fn boundary_input_is_quiet_on_handled_input() {
    let check = builtin("boundary-input");
    let handled: Handler = Arc::new(|req| {
        let v = query(req, "q").unwrap_or_default();
        if v.is_empty() || v.len() > 1000 {
            Reply::new(400, "bad request")
        } else {
            Reply::ok("ok")
        }
    });
    assert_quiet(
        &run_at(&check, GET_Q, "q", handled).await,
        "clean 400s are handled input",
    );
    // A 500 for anything but the original value is already in the control
    // distribution.
    let always: Handler = Arc::new(|req| {
        if query(req, "q").as_deref() == Some("hello") {
            Reply::ok("ok")
        } else {
            Reply::new(500, "Internal Server Error")
        }
    });
    assert_quiet(
        &run_at(&check, GET_Q, "q", always).await,
        "500 for every other value",
    );
    assert_quiet(
        &run_at(&check, GET_Q, "q", junk_handler("")).await,
        "a junk page",
    );
}

// --- F2: host-injection through a discovered `header:Host` point ---------

#[tokio::test]
async fn host_injection_runs_at_the_discovered_host_point() {
    let check = builtin("host-injection");
    let echo_host: Handler = Arc::new(|req| {
        Reply::ok(format!(
            "<a href=\"http://{}/reset\">reset</a>",
            header_value(req, "host").unwrap_or_default()
        ))
    });
    // `run_at` asserts the registry offers the check at the discovered point.
    let report = run_at(&check, GET_Q, "Host", echo_host).await;
    assert!(report.verdict.matched(), "{:?}", report.verdict);

    let fixed: Handler = Arc::new(|_req| Reply::ok("<a href=\"http://site.test/reset\">reset</a>"));
    assert_quiet(&run_at(&check, GET_Q, "Host", fixed).await, "a fixed host");
}

// --- F1: one slow response never confirms a time check -------------------

const TIME_CHECK: &str = r#"
    [check]
    id = "time-two-samples"
    kind = "single"
    severity = "high"
    contexts = ["param.value"]
    payloads = ["SLOWMARK"]
    [check.detect]
    mode = "any"
      [[check.detect.of]]
      type = "time"
      threshold_ms = 200
      samples = 2
    [check.run]
    calibrate = true
    control_samples = 1
"#;

#[tokio::test]
async fn a_single_stalled_response_does_not_confirm_a_time_check() {
    let check = Check::from_toml(TIME_CHECK.as_bytes(), &NoFileResolver).unwrap();
    // Only the FIRST marker request stalls (a hiccup, not an injected delay).
    let stalled = Arc::new(AtomicUsize::new(0));
    let hiccup: Handler = Arc::new(move |req| {
        let mut r = Reply::ok("ok");
        if contains(req, b"SLOWMARK") && stalled.fetch_add(1, Ordering::SeqCst) == 0 {
            r.delay = Duration::from_millis(400);
        }
        r
    });
    let report = run_at(&check, GET_Q, "q", hiccup).await;
    assert_quiet(&report, "one stalled response is not a delay");
    // baseline + 1 control + 2 samples of the one payload.
    assert_eq!(report.requests_sent, 4);

    // A real, repeatable delay still matches, at full sample confidence.
    let delayed: Handler = Arc::new(|req| {
        let mut r = Reply::ok("ok");
        if contains(req, b"SLOWMARK") {
            r.delay = Duration::from_millis(400);
        }
        r
    });
    let report = run_at(&check, GET_Q, "q", delayed).await;
    let issue = report.issue().expect("a repeatable delay matches");
    assert!(issue.confidence > 0.5, "{}", issue.confidence);
}

// === "Tamper and nothing changed" (E4 negation, E5 repeat controls, E6) ===

/// The value of cookie `name`.
fn cookie(req: &[u8], name: &str) -> Option<String> {
    let head = find(req, b"\r\n\r\n").map_or(req, |p| &req[..p]);
    header_value(head, "cookie")?.split(';').find_map(|pair| {
        let (n, v) = pair.trim().split_once('=')?;
        (n == name).then(|| v.to_owned())
    })
}

/// The percent-decoded value of form field `name` in the body.
fn form(req: &[u8], name: &str) -> Option<String> {
    let body = find(req, b"\r\n\r\n").map(|p| &req[p + 4..])?;
    String::from_utf8_lossy(body).split('&').find_map(|pair| {
        let (n, v) = pair.split_once('=').unwrap_or((pair, ""));
        (n == name).then(|| percent_decode(v))
    })
}

const GET_SESSION: &str =
    "GET /account HTTP/1.1\r\nHost: h\r\nCookie: session=abc123; theme=dark\r\n\r\n";

#[tokio::test]
async fn session_not_enforced_fires_when_the_cookie_does_not_matter() {
    let check = builtin("session-not-enforced");
    let public: Handler = Arc::new(|_req| Reply::ok("<h1>Account</h1><p>balance: 42</p>"));
    let report = run_at(&check, GET_SESSION, "session", public).await;
    let issue = report.issue().expect("an issue");
    // A lead, never a confirmation.
    assert!(issue.confidence <= 0.5, "{}", issue.confidence);
    assert_eq!(issue.severity, hexe_core::findings::Severity::Info);
    assert!(issue.info.verify.is_some());
    assert!(issue.to_finding_draft().description.contains("To verify:"));
    // baseline + 2 repeat controls + 1 payload.
    assert_eq!(report.requests_sent, 4);

    // The same on a page with per-request junk: repeat controls absorb it.
    assert!(run_at(&check, GET_SESSION, "session", junk_handler(""))
        .await
        .verdict
        .matched());
}

#[tokio::test]
async fn session_not_enforced_is_quiet_when_the_session_is_checked() {
    let check = builtin("session-not-enforced");
    let hard: Handler = Arc::new(|req| {
        if cookie(req, "session").as_deref() == Some("abc123") {
            Reply::ok("<h1>Account</h1><p>balance: 42</p>")
        } else {
            Reply::new(401, "sign in")
        }
    });
    assert_quiet(
        &run_at(&check, GET_SESSION, "session", hard).await,
        "a 401 for a bad session",
    );
    // A soft failure: 200 with a login page instead, on a junk-laden site.
    let seq = Arc::new(AtomicUsize::new(0));
    let soft: Handler = Arc::new(move |req| {
        if cookie(req, "session").as_deref() == Some("abc123") {
            Reply::ok(junk_page(
                &seq,
                "account overview for alice, balance 42, last login today",
            ))
        } else {
            Reply::ok("<form action=/login><input name=user><input name=pass></form>")
        }
    });
    assert_quiet(
        &run_at(&check, GET_SESSION, "session", soft).await,
        "a login page for a bad session",
    );
    // The control group never tampers: a correctly rejected token must not
    // become part of the control distribution (the reason for `repeat`).
    // A session-named cookie whose value the page renders is quiet.
    let sid: Handler = Arc::new(|req| {
        Reply::ok(format!(
            "<body class=\"{}\">hello</body>",
            html_encode(&cookie(req, "sid").unwrap_or_default())
        ))
    });
    assert_quiet(
        &run_at(
            &check,
            "GET /account HTTP/1.1\r\nHost: h\r\nCookie: sid=dark; theme=dark\r\n\r\n",
            "sid",
            sid,
        )
        .await,
        "a cookie the page does depend on",
    );
    // QA-2603: a preference cookie (`theme`) is not a session cookie; the
    // check is not offered there at all.
    let msg = HttpMessage::request(GET_SESSION.as_bytes().to_vec());
    let theme = point(&msg, "theme");
    assert!(
        !CheckRegistry::builtin()
            .unwrap()
            .checks_for_point(&theme)
            .iter()
            .any(|c| c.id() == "session-not-enforced"),
        "session-not-enforced is offered at the non-session cookie `theme`"
    );
}

#[tokio::test]
async fn a_response_precondition_ends_not_applicable_after_one_request() {
    let check = builtin("session-not-enforced");
    let missing: Handler = Arc::new(|_req| Reply::new(404, "not found"));
    let report = run_at(&check, GET_SESSION, "session", missing).await;
    assert!(report.verdict.not_applicable(), "{:?}", report.verdict);
    assert_eq!(report.requests_sent, 1, "only the baseline was sent");
}

const POST_FORM: &str = "POST /transfer HTTP/1.1\r\nHost: h\r\nOrigin: https://site.test\r\n\
    Authorization: Bearer real-token\r\n\
    Content-Type: application/x-www-form-urlencoded\r\nContent-Length: 34\r\n\r\n\
    amount=5&csrf_token=tok123&to=bob1";

#[tokio::test]
async fn csrf_origin_and_auth_checks_fire_when_nothing_is_validated() {
    let lax: Handler = Arc::new(|_req| Reply::ok("transfer complete"));
    for (id, name) in [
        ("csrf-token-not-validated", "csrf_token"),
        ("origin-not-validated", "Origin"),
        ("auth-header-not-enforced", "Authorization"),
    ] {
        let report = run_at(&builtin(id), POST_FORM, name, lax.clone()).await;
        assert!(report.verdict.matched(), "{id}: {:?}", report.verdict);
    }
}

#[tokio::test]
async fn csrf_origin_and_auth_checks_are_quiet_when_validated() {
    let strict: Handler = Arc::new(|req| {
        let head = find(req, b"\r\n\r\n").map_or(req, |p| &req[..p]);
        if form(req, "csrf_token").as_deref() != Some("tok123") {
            Reply::new(403, "bad token")
        } else if header_value(head, "origin").as_deref() != Some("https://site.test") {
            Reply::new(403, "bad origin")
        } else if header_value(head, "authorization").as_deref() != Some("Bearer real-token") {
            Reply::new(401, "bad credential")
        } else {
            Reply::ok("transfer complete")
        }
    });
    for (id, name) in [
        ("csrf-token-not-validated", "csrf_token"),
        ("origin-not-validated", "Origin"),
        ("auth-header-not-enforced", "Authorization"),
    ] {
        assert_quiet(
            &run_at(&builtin(id), POST_FORM, name, strict.clone()).await,
            id,
        );
    }
}

#[tokio::test]
async fn a_request_precondition_ends_not_applicable_without_sending() {
    // The CSRF check only makes sense on a state-changing method.
    let check = builtin("csrf-token-not-validated");
    let (addr, served) = start_server(Arc::new(|_req| Reply::ok("ok"))).await;
    let msg =
        HttpMessage::request(b"GET /form?csrf_token=tok123 HTTP/1.1\r\nHost: h\r\n\r\n".to_vec());
    let point = point(&msg, "csrf_token");
    let runner = ScanRunner::new(SendEngine::new(
        Client::new(ClientConfig::default()).unwrap(),
    ));
    let report = runner
        .run(
            &check,
            &InsertionTarget::at_point(target(addr), msg, point),
            "fixture",
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    assert!(report.verdict.not_applicable(), "{:?}", report.verdict);
    assert_eq!(report.requests_sent, 0);
    assert_eq!(served.load(Ordering::SeqCst), 0, "nothing was sent");
}

const POST_LOGIN: &str = "POST /login HTTP/1.1\r\nHost: h\r\n\
    Content-Type: application/x-www-form-urlencoded\r\nContent-Length: 29\r\n\r\n\
    username=alice&password=wrong";

#[tokio::test]
async fn identifier_enumeration_fires_on_a_different_answer_for_an_unknown_user() {
    let check = builtin("identifier-enumeration");
    let leaky: Handler = Arc::new(|req| {
        if form(req, "username").as_deref() == Some("alice") {
            Reply::new(401, "<p>Wrong password for this account.</p>")
        } else {
            Reply::new(
                404,
                "<p>No such user. Would you like to register a new account?</p>",
            )
        }
    });
    assert!(run_at(&check, POST_LOGIN, "username", leaky)
        .await
        .verdict
        .matched());

    let uniform: Handler = Arc::new(|_req| Reply::new(401, "<p>Invalid username or password.</p>"));
    assert_quiet(
        &run_at(&check, POST_LOGIN, "username", uniform).await,
        "one generic answer",
    );
    let seq = Arc::new(AtomicUsize::new(0));
    let uniform_junk: Handler =
        Arc::new(move |_req| Reply::new(401, junk_page(&seq, "Invalid username or password.")));
    assert_quiet(
        &run_at(&check, POST_LOGIN, "username", uniform_junk).await,
        "one generic answer with per-request junk",
    );
    // Not offered on the password field: the join is by name.
    let msg = HttpMessage::request(POST_LOGIN.as_bytes().to_vec());
    let registry = CheckRegistry::builtin().unwrap();
    assert!(!registry
        .checks_for_point(&point(&msg, "password"))
        .iter()
        .any(|c| c.id() == "identifier-enumeration"));
}

// === E10: `new_only` signatures; E4: a set quorum; E5: typed controls ===

fn custom(toml: &str) -> Check {
    Check::from_toml(toml.as_bytes(), &NoFileResolver).expect("check loads")
}

#[tokio::test]
async fn a_new_only_signature_ignores_text_the_baseline_already_shows() {
    let check = custom(
        r#"
        [check]
        id = "sig-new-only"
        kind = "single"
        contexts = ["param.value"]
        payloads = ["hexeD1al'"]
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "signature"
          new_only = true
          patterns = ["error in your SQL syntax"]
        [check.run]
        calibrate = false
        "#,
    );
    // No `diff` crutch: the help page that always quotes the error is quiet…
    let help: Handler =
        Arc::new(|_req| Reply::ok("You have an error in your SQL syntax (example)"));
    let report = run_at(&check, GET_Q, "q", help).await;
    assert_quiet(&report, "text the baseline already shows");
    assert_eq!(
        report.requests_sent, 2,
        "a baseline was sent for `new_only`"
    );
    // …and the error that only the payload causes still fires.
    let report = run_at(
        &check,
        GET_Q,
        "q",
        dialect_handler("'", "You have an error in your SQL syntax"),
    )
    .await;
    assert!(report.verdict.matched());
}

#[tokio::test]
async fn min_matched_requires_a_quorum_of_the_response_set() {
    let check = custom(
        r#"
        [check]
        id = "quorum"
        kind = "sequence"
        contexts = ["param.value"]
        payloads = ["hexeQuorum"]
        [[check.step]]
        id = "spend"
        source = "insertion"
        repeat = 4
        [check.detect]
        mode = "all"
          [[check.detect.of]]
          type = "signature"
          patterns = ["COUPON-APPLIED"]
          min_matched = 2
        [check.run]
        calibrate = false
        "#,
    );
    // A one-time action that succeeds for the first `n` requests only.
    let server = |n: usize| -> Handler {
        let used = Arc::new(AtomicUsize::new(0));
        Arc::new(move |_req| {
            if used.fetch_add(1, Ordering::SeqCst) < n {
                Reply::ok("COUPON-APPLIED")
            } else {
                Reply::new(409, "coupon already used")
            }
        })
    };
    assert_quiet(
        &run_at(&check, GET_Q, "q", server(1)).await,
        "one success is the intended behaviour",
    );
    let report = run_at(&check, GET_Q, "q", server(2)).await;
    let issue = report.issue().expect("two successes is an overrun");
    assert_eq!(
        issue.hit.set_summary.as_ref().map(|s| (s.total, s.matched)),
        Some((4, 2))
    );
}

#[tokio::test]
async fn typed_controls_keep_the_shape_of_the_original_value() {
    let check = custom(
        r#"
        [check]
        id = "typed"
        kind = "single"
        contexts = ["param.value"]
        payloads = ["hexeNotANumber"]
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "diff"
          dimensions = ["status"]
        [check.run]
        calibrate = true
        control = "typed"
        control_samples = 2
        "#,
    );
    let seen: Arc<std::sync::Mutex<Vec<String>>> = Arc::default();
    let log = seen.clone();
    let numeric: Handler = Arc::new(move |req| {
        let v = query(req, "id").unwrap_or_default();
        log.lock().unwrap().push(v.clone());
        if v.parse::<u32>().is_ok() {
            Reply::ok("item")
        } else {
            Reply::new(400, "id must be a number")
        }
    });
    let raw = "GET /item?id=1042 HTTP/1.1\r\nHost: h\r\n\r\n";
    let report = run_at(&check, raw, "id", numeric).await;
    // The controls were other 4-digit numbers, so "valid input" is the control
    // distribution and the 400 for a non-number is a real divergence. (With
    // canary controls the 400 would already be in the distribution.)
    assert!(report.verdict.matched(), "{:?}", report.verdict);
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 4);
    assert_eq!(seen[0], "1042");
    for control in &seen[1..3] {
        assert_eq!(control.len(), 4, "{seen:?}");
        assert!(
            control.parse::<u32>().is_ok() && control != "1042",
            "{seen:?}"
        );
    }
    assert_ne!(seen[1], seen[2]);
}
