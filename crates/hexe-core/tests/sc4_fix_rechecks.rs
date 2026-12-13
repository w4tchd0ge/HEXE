//! QA re-checks of the SC4 review fix round, one adversarial case each,
//! written by QA (not the implementer's own regression tests): the body
//! rewrite's `Content-Length` on a real kept connection, the per-family cap
//! on families the implementer's tests do not cover, payload shapes and
//! framing headers at the append point, and broad queries vs names/keys.
//! Loopback only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use hexe_core::http::HttpMessage;
use hexe_core::insertion::{
    build_request, discover_with, BuildOptions, Context, ContextQuery, DiscoverOptions,
    InsertionPoint, MAX_STRUCTURAL_PER_FAMILY,
};
use hexe_core::net::{Client, ClientConfig, Scheme, Target};
use hexe_core::send::{PointLabel, Rewrite, SendEngine, SendParams, SendPlan, Step};

fn on() -> DiscoverOptions {
    DiscoverOptions {
        headers: true,
        host: true,
        structural: true,
    }
}

fn family(points: &[InsertionPoint], label: &str) -> usize {
    points
        .iter()
        .filter(|p| p.context.taxonomy() == label)
        .count()
}

// --- 54716747: Content-Length after a body rewrite, on a kept connection -----

/// One request as a `Content-Length`-framed server read it.
#[derive(Debug, Clone)]
struct Seen {
    line: String,
    body: Vec<u8>,
}

/// A keep-alive server that frames every request strictly by its
/// `Content-Length` (as a real one does): a stale length makes the next
/// request start inside the body, which the log shows.
async fn framing_server() -> (u16, Arc<Mutex<Vec<Seen>>>, Arc<Mutex<usize>>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
    let conns: Arc<Mutex<usize>> = Arc::default();
    let (s2, c2) = (seen.clone(), conns.clone());
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = l.accept().await else {
                return;
            };
            *c2.lock().unwrap() += 1;
            let s3 = s2.clone();
            tokio::spawn(async move {
                let mut buf: Vec<u8> = Vec::new();
                loop {
                    let head_end = loop {
                        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            break p + 4;
                        }
                        let mut t = [0u8; 4096];
                        match sock.read(&mut t).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => buf.extend_from_slice(&t[..n]),
                        }
                    };
                    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
                    let clen = head
                        .lines()
                        .find_map(|l| {
                            let (n, v) = l.split_once(':')?;
                            n.trim()
                                .eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse::<usize>().ok())?
                        })
                        .unwrap_or(0);
                    while buf.len() < head_end + clen {
                        let mut t = [0u8; 4096];
                        match tokio::time::timeout(Duration::from_secs(2), sock.read(&mut t)).await
                        {
                            Ok(Ok(n)) if n > 0 => buf.extend_from_slice(&t[..n]),
                            _ => return,
                        }
                    }
                    s3.lock().unwrap().push(Seen {
                        line: head.lines().next().unwrap_or_default().to_owned(),
                        body: buf[head_end..head_end + clen].to_vec(),
                    });
                    buf.drain(..head_end + clen);
                    if sock
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
                        .await
                        .is_err()
                    {
                        return;
                    }
                }
            });
        }
    });
    (port, seen, conns)
}

fn form(path: &str, body: &str) -> HttpMessage {
    HttpMessage::request(
        format!(
            "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\
             Content-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .into_bytes(),
    )
}

/// A shorter and a longer body rewrite, then a third request, all on one
/// kept connection: the server must read three requests with exactly the
/// rewritten bodies (no desync into the next request).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn body_rewrites_keep_a_shared_connection_in_sync() {
    let (port, seen, conns) = framing_server().await;
    let steps = vec![
        Step::template(form("/one", "user=alice&csrf=OLDTOKEN1")).with_rewrite(Rewrite {
            point: PointLabel::new("body.form.csrf"),
            value: "N".into(),
        }),
        Step::template(form("/two", "user=alice&csrf=X")).with_rewrite(Rewrite {
            point: PointLabel::new("body.form.csrf"),
            value: "A-MUCH-LONGER-TOKEN-THAN-BEFORE".into(),
        }),
        Step::template(form("/three", "z=1")),
    ];
    let engine = SendEngine::new(Client::new(ClientConfig::default()).unwrap());
    let target = Target::new(Scheme::Http, "127.0.0.1".to_owned(), port);
    let report = engine
        .execute(
            &SendPlan::sequence_shared(),
            &target,
            &steps,
            &SendParams {
                timeout: Some(Duration::from_secs(5)),
                max_response_body: None,
            },
            &CancellationToken::new(),
        )
        .await
        .expect("plan runs");
    let _ = report;
    let seen = seen.lock().unwrap().clone();
    let got: Vec<(String, String)> = seen
        .iter()
        .map(|s| {
            (
                s.line.clone(),
                String::from_utf8_lossy(&s.body).into_owned(),
            )
        })
        .collect();
    assert_eq!(
        got,
        vec![
            (
                "POST /one HTTP/1.1".to_owned(),
                "user=alice&csrf=N".to_owned()
            ),
            (
                "POST /two HTTP/1.1".to_owned(),
                "user=alice&csrf=A-MUCH-LONGER-TOKEN-THAN-BEFORE".to_owned()
            ),
            ("POST /three HTTP/1.1".to_owned(), "z=1".to_owned()),
        ],
        "the kept connection desynced"
    );
    assert_eq!(*conns.lock().unwrap(), 1, "not one shared connection");
}

// --- 6ed9f42b: the per-family cap on the families not covered upstream -----

/// QA-2636: 100k JSON keys and 50k nested objects: `body.json.key`,
/// `body.json.raw` and `body.json.append` each stay within the cap.
#[test]
fn a_hundred_thousand_json_keys_and_objects_are_capped() {
    let mut body = String::from("{");
    for i in 0..100_000 {
        if i > 0 {
            body.push(',');
        }
        if i % 2 == 0 {
            body.push_str(&format!("\"k{i}\":{{\"n\":{i}}}"));
        } else {
            body.push_str(&format!("\"k{i}\":{i}"));
        }
    }
    body.push('}');
    let raw = format!(
        "POST /j HTTP/1.1\r\nHost: h\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let msg = HttpMessage::request(raw.into_bytes());
    let t = Instant::now();
    let pts = discover_with(&msg, on()).structural;
    assert!(
        t.elapsed() < Duration::from_secs(60),
        "took {:?}",
        t.elapsed()
    );
    for label in ["body.json.key", "body.json.raw", "body.json.append"] {
        let n = family(&pts, label);
        assert!(
            n <= MAX_STRUCTURAL_PER_FAMILY,
            "{label}: {n} points, cap {MAX_STRUCTURAL_PER_FAMILY}"
        );
    }
}

/// 100k cookies and 20k headers: `cookie.name` and `header.name` capped.
#[test]
fn a_hundred_thousand_cookie_and_header_names_are_capped() {
    let cookies: Vec<String> = (0..100_000).map(|i| format!("c{i}=1")).collect();
    let headers: String = (0..20_000).map(|i| format!("X-H{i}: 1\r\n")).collect();
    let raw = format!(
        "GET / HTTP/1.1\r\nHost: h\r\nCookie: {}\r\n{headers}\r\n",
        cookies.join("; ")
    );
    let msg = HttpMessage::request(raw.into_bytes());
    let t = Instant::now();
    let pts = discover_with(&msg, on()).structural;
    assert!(
        t.elapsed() < Duration::from_secs(60),
        "took {:?}",
        t.elapsed()
    );
    for label in ["cookie.name", "header.name"] {
        let n = family(&pts, label);
        assert!(
            n <= MAX_STRUCTURAL_PER_FAMILY,
            "{label}: {n} points, cap {MAX_STRUCTURAL_PER_FAMILY}"
        );
    }
    assert_eq!(family(&pts, "header.append"), 1);
}

/// One name repeated 100k times is one append point, named byte-exact.
#[test]
fn one_name_repeated_a_hundred_thousand_times_is_one_point() {
    let q: Vec<&str> = std::iter::repeat_n("a%2Bb=1", 100_000).collect();
    let raw = format!("GET /p?{} HTTP/1.1\r\nHost: h\r\n\r\n", q.join("&"));
    let msg = HttpMessage::request(raw.into_bytes());
    let pts = discover_with(&msg, on()).structural;
    let append: Vec<&InsertionPoint> = pts
        .iter()
        .filter(|p| p.context == Context::ParamAppend)
        .collect();
    assert_eq!(append.len(), 1, "{} append points", append.len());
    let out = build_request(&msg, &[(append[0], b"hexe1")], BuildOptions::default()).unwrap();
    let line = String::from_utf8_lossy(out.as_bytes())
        .split("\r\n")
        .next()
        .unwrap_or_default()
        .to_owned();
    assert!(
        line.ends_with("&a%2Bb=hexe1 HTTP/1.1"),
        "copy not byte-exact: …{}",
        &line[line.len().saturating_sub(40)..]
    );
}

// --- 5e920dd7: framing headers refused at the append point -------------------

/// Case and whitespace variants of the framing headers are refused too.
#[test]
fn framing_header_variants_are_refused_at_header_append() {
    let msg =
        HttpMessage::request(b"POST /a HTTP/1.1\r\nHost: h\r\nContent-Length: 1\r\n\r\nx".to_vec());
    let p = discover_with(&msg, on())
        .structural
        .into_iter()
        .find(|p| p.context == Context::HeaderAppend)
        .expect("header.append");
    for payload in [
        &b"content-length: 0"[..],
        b"CONTENT-LENGTH:0",
        b"Transfer-Encoding: chunked",
        b"transfer-encoding :chunked",
        b"Transfer-Encoding\t: chunked",
    ] {
        if let Ok(out) = build_request(&msg, &[(&p, payload)], BuildOptions::default()) {
            let n_cl = out
                .headers()
                .iter()
                .filter(|h| {
                    out.span_bytes(h.name)
                        .eq_ignore_ascii_case(b"content-length")
                })
                .count();
            let te = out.headers().iter().any(|h| {
                String::from_utf8_lossy(out.span_bytes(h.name))
                    .trim()
                    .eq_ignore_ascii_case("transfer-encoding")
            });
            assert!(
                n_cl <= 1 && !te,
                "framing header {:?} appended: {}",
                String::from_utf8_lossy(payload),
                String::from_utf8_lossy(out.as_bytes())
            );
        }
    }
}

// --- 9c5cb6ce: broad queries vs names, keys and the whole path ---------------

/// A qualifier on a broad query does not sneak a value check onto a name.
#[test]
fn qualified_broad_queries_do_not_match_header_names() {
    for q in ["header:custom", "header:standard", "header.name:custom"] {
        let query = ContextQuery::parse(q);
        let name = Context::HeaderName(hexe_core::insertion::HeaderClass::Custom);
        let expect = q.starts_with("header.name");
        assert_eq!(query.matches(&name), expect, "`{q}` vs header.name:custom");
    }
    assert!(!ContextQuery::parse("path").matches(&Context::PathFull));
    assert!(ContextQuery::parse("path").matches(&Context::PathSegment));
}

/// QA-2636 re-check: 20k nested objects (`{"a":{"a":…}}`) — every JSON
/// family stays capped and the walk stays fast (no path per object past
/// the cap), and the root object (opened first) keeps its append point.
#[test]
fn qa2636_deeply_nested_objects_stay_capped_and_fast() {
    let depth = 20_000;
    let mut body = String::new();
    for _ in 0..depth {
        body.push_str("{\"a\":");
    }
    body.push('1');
    for _ in 0..depth {
        body.push('}');
    }
    let raw = format!(
        "POST /j HTTP/1.1\r\nHost: h\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let msg = HttpMessage::request(raw.into_bytes());
    let t = Instant::now();
    let pts = discover_with(&msg, on()).structural;
    assert!(
        t.elapsed() < Duration::from_secs(30),
        "took {:?}",
        t.elapsed()
    );
    for label in ["body.json.key", "body.json.raw", "body.json.append"] {
        let n = family(&pts, label);
        assert!(
            n <= MAX_STRUCTURAL_PER_FAMILY,
            "{label}: {n} points, cap {MAX_STRUCTURAL_PER_FAMILY}"
        );
    }
    assert!(
        family(&pts, "body.json.append") > 0,
        "the outer objects keep their append points"
    );
}

/// QA-2637 re-check: a `[check] disabled` member arriving **inline** (not a
/// built-in id), listed twice, is still never selected and is reported once.
#[test]
fn qa2637_an_inline_disabled_member_listed_twice_is_never_selected() {
    use hexe_core::scanner::{CheckRegistry, NoCheckSource, NoFileResolver, Profile};
    let toml = r#"
        [profile]
        id = "qa-inline-disabled"
        name = "QA inline disabled"
        [[profile.check]]
        inline = """
        [check]
        id = "qa-off"
        kind = "single"
        severity = "high"
        disabled = true
        payloads = ["hexeqa"]
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "signature"
          patterns = ["hexeqa"]
        """
        [[profile.check]]
        id = "qa-off"
    "#;
    let profile =
        Profile::load(toml.as_bytes(), &NoCheckSource, &NoFileResolver).expect("profile loads");
    assert!(
        profile.member_errors().is_empty(),
        "{:?}",
        profile.member_errors()
    );
    let mut reg = CheckRegistry::new();
    profile.register_into(&mut reg);
    assert!(reg.get("qa-off").is_some(), "the inline member registers");
    assert!(
        profile.selected_checks(&reg).is_empty(),
        "a disabled check is selected"
    );
    assert_eq!(profile.disabled_members(&reg), ["qa-off"]);
    assert!(profile.missing_members(&reg).is_empty());
}
