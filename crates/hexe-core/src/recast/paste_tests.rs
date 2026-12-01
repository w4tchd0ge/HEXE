#![allow(clippy::unwrap_used, clippy::expect_used)]

use proptest::prelude::*;

use super::*;
use crate::http::HttpMessage;
use crate::net::{Scheme, Target};

fn text(m: &HttpMessage) -> String {
    String::from_utf8_lossy(m.as_bytes()).into_owned()
}

fn paste(s: &str) -> Pasted {
    parse_pasted(s).unwrap()
}

// ---- curl fixtures ---------------------------------------------------------

#[test]
fn chrome_bash_copy_as_curl() {
    let p = paste(
        r#"curl 'https://api.example.com/v1/items?page=2' \
  -H 'accept: application/json, text/plain, */*' \
  -H 'accept-language: en-US,en;q=0.9' \
  -H 'content-type: application/json' \
  -b 'sid=abc123; theme=dark' \
  -H 'origin: https://app.example.com' \
  -H 'user-agent: Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36' \
  --data-raw $'{"name":"it\'s","n":1}'"#,
    );
    let body = r#"{"name":"it's","n":1}"#;
    assert_eq!(p.format, PasteFormat::Curl);
    assert_eq!(
        p.target,
        Some(Target::new(Scheme::Https, "api.example.com", 443))
    );
    assert_eq!(
        text(&p.request),
        format!(
            "POST /v1/items?page=2 HTTP/1.1\r\n\
             Host: api.example.com\r\n\
             accept: application/json, text/plain, */*\r\n\
             accept-language: en-US,en;q=0.9\r\n\
             content-type: application/json\r\n\
             Cookie: sid=abc123; theme=dark\r\n\
             origin: https://app.example.com\r\n\
             user-agent: Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36\r\n\
             Content-Length: {}\r\n\r\n{body}",
            body.len()
        )
    );
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
}

#[test]
fn chrome_cmd_copy_as_curl() {
    let p = paste(
        "curl ^\"https://api.example.com/v1/items?a=1^&b=2^\" ^\r\n  -H ^\"accept: */*^\" ^\r\n  -b ^\"sid=abc123^\" ^\r\n  --data-raw ^\"^{^\\^\"q^\\^\":^\\^\"x y^\\^\"^}^\" ^\r\n  --compressed\r\n",
    );
    let body = r#"{"q":"x y"}"#;
    assert_eq!(
        text(&p.request),
        format!(
            "POST /v1/items?a=1&b=2 HTTP/1.1\r\n\
             Host: api.example.com\r\n\
             accept: */*\r\n\
             Cookie: sid=abc123\r\n\
             Accept-Encoding: deflate, gzip, br, zstd\r\n\
             Content-Type: application/x-www-form-urlencoded\r\n\
             Content-Length: {}\r\n\r\n{body}",
            body.len()
        )
    );
}

#[test]
fn firefox_copy_as_curl() {
    let p = paste(
        "curl 'https://www.example.org/login' -X POST -H 'User-Agent: Mozilla/5.0 (X11; Linux x86_64; rv:131.0) Gecko/20100101 Firefox/131.0' -H 'Accept: */*' -H 'Accept-Encoding: gzip, deflate, br, zstd' -H 'Content-Type: application/x-www-form-urlencoded' -H 'Origin: https://www.example.org' -H 'Connection: keep-alive' -H 'Cookie: a=1' --data-raw 'user=bob&pass=s3cr%21t'",
    );
    assert_eq!(
        text(&p.request),
        "POST /login HTTP/1.1\r\n\
         Host: www.example.org\r\n\
         User-Agent: Mozilla/5.0 (X11; Linux x86_64; rv:131.0) Gecko/20100101 Firefox/131.0\r\n\
         Accept: */*\r\n\
         Accept-Encoding: gzip, deflate, br, zstd\r\n\
         Content-Type: application/x-www-form-urlencoded\r\n\
         Origin: https://www.example.org\r\n\
         Connection: keep-alive\r\n\
         Cookie: a=1\r\n\
         Content-Length: 22\r\n\r\n\
         user=bob&pass=s3cr%21t"
    );
}

#[test]
fn copy_as_curl_matches_reference() {
    let p = paste(
        "curl -i -s -k -X $'POST' \\\n    -H $'Host: target.example' -H $'Content-Type: application/x-www-form-urlencoded' -H $'Content-Length: 7' \\\n    -b $'session=xyz; csrf=abc' \\\n    --data-binary $'a=1&b=2' \\\n    $'https://target.example/login'",
    );
    assert_eq!(
        text(&p.request),
        "POST /login HTTP/1.1\r\n\
         Host: target.example\r\n\
         Content-Type: application/x-www-form-urlencoded\r\n\
         Content-Length: 7\r\n\
         Cookie: session=xyz; csrf=abc\r\n\r\n\
         a=1&b=2"
    );
    assert!(p.hints.insecure);
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
}

#[test]
fn multipart_form() {
    let p = paste(
        r#"curl -F 'name=bob' -F 'file=@/tmp/a.txt;type=text/plain' -F 'q="a;b"' --form-string 'raw=@x;type=y' https://x.example/upload"#,
    );
    let req = &p.request;
    assert!(text(req).starts_with("POST /upload HTTP/1.1\r\nHost: x.example\r\n"));
    let ct = String::from_utf8(req.header_value("content-type").unwrap().to_vec()).unwrap();
    let boundary = ct.strip_prefix("multipart/form-data; boundary=").unwrap();
    let expected = format!(
        "--{b}\r\nContent-Disposition: form-data; name=\"name\"\r\n\r\nbob\r\n\
         --{b}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.txt\"\r\nContent-Type: text/plain\r\n\r\n\r\n\
         --{b}\r\nContent-Disposition: form-data; name=\"q\"\r\n\r\na;b\r\n\
         --{b}\r\nContent-Disposition: form-data; name=\"raw\"\r\n\r\n@x;type=y\r\n\
         --{b}--\r\n",
        b = boundary
    );
    assert_eq!(String::from_utf8_lossy(req.body()), expected);
    assert_eq!(
        req.header_value("content-length").unwrap(),
        expected.len().to_string().as_bytes()
    );
    assert_eq!(p.warnings.len(), 1, "{:?}", p.warnings);
    assert!(p.warnings[0].contains("reading a file"));
    // The body is well-formed multipart: the message model finds all parts.
    assert_eq!(req.body_params().len(), 4);
}

#[test]
fn get_moves_data_into_the_query() {
    let p = paste("curl -G -d 'q=1' --data-urlencode 'name=a b&c' --data-urlencode '=x/y' https://x.example/search?x=0");
    assert_eq!(
        text(&p.request),
        "GET /search?x=0&q=1&name=a%20b%26c&x%2Fy HTTP/1.1\r\nHost: x.example\r\n\r\n"
    );
    let p = paste("curl -G -I -d a=1 http://x.example");
    assert!(text(&p.request).starts_with("HEAD /?a=1 HTTP/1.1\r\n"));
}

#[test]
fn basic_auth_from_user_and_url() {
    let p = paste("curl -u alice:pw https://x.example/");
    assert_eq!(
        p.request.header_value("authorization"),
        Some(&b"Basic YWxpY2U6cHc="[..])
    );
    let p = paste("curl 'https://bob:p%40ss@x.example:8443/a'");
    // base64("bob:p@ss")
    assert_eq!(
        p.request.header_value("authorization"),
        Some(&b"Basic Ym9iOnBAc3M="[..])
    );
    assert_eq!(
        p.target,
        Some(Target::new(Scheme::Https, "x.example", 8443))
    );
    assert_eq!(p.request.header_value("host"), Some(&b"x.example:8443"[..]));
    let p = paste("curl -u alice https://x.example/");
    assert_eq!(
        p.request.header_value("authorization"),
        Some(&b"Basic YWxpY2U6"[..])
    );
    assert_eq!(p.warnings.len(), 1);
}

#[test]
fn short_option_clusters_and_misc_flags() {
    let p = paste("curl -sSLXPUT -dx=1 -A 'agent/1' -e 'https://ref/;auto' --http2 --max-redirs 4 -r 0-99 --oauth2-bearer tok http://[::1]:8080/p");
    assert_eq!(
        text(&p.request),
        "PUT /p HTTP/2\r\nHost: [::1]:8080\r\nUser-Agent: agent/1\r\nReferer: https://ref/\r\nRange: bytes=0-99\r\nAuthorization: Bearer tok\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 3\r\n\r\nx=1"
    );
    assert!(p.hints.follow_redirects);
    assert_eq!(p.hints.max_redirects, Some(4));
    let tab = p.into_tab();
    assert_eq!(tab.options().follow_redirects, RedirectPolicy::Always);
    assert_eq!(tab.options().max_redirects, 4);
    assert!(!tab.is_sending());
}

#[test]
fn header_removal_and_empty_headers() {
    let p = paste("curl -H 'Host:' -H 'X-Empty;' -H 'Content-Type:' -H 'Accept: a' -H 'Accept:' -d x https://x.example/");
    assert_eq!(
        text(&p.request),
        "POST / HTTP/1.1\r\nX-Empty: \r\nContent-Length: 1\r\n\r\nx"
    );
    let p = paste("curl -H 'Host: other' -A ua -H 'User-Agent: mine' https://x.example/");
    assert_eq!(
        text(&p.request),
        "GET / HTTP/1.1\r\nHost: other\r\nUser-Agent: mine\r\n\r\n"
    );
    assert_eq!(p.target, Some(Target::new(Scheme::Https, "x.example", 443)));
}

#[test]
fn json_head_and_url_option() {
    let p = paste(r#"curl --json '{"a":1}' --url https://x.example/api"#);
    assert_eq!(
        text(&p.request),
        "POST /api HTTP/1.1\r\nHost: x.example\r\nAccept: application/json\r\nContent-Type: application/json\r\nContent-Length: 7\r\n\r\n{\"a\":1}"
    );
    let p = paste("curl --head x.example/a#frag");
    assert_eq!(
        text(&p.request),
        "HEAD /a HTTP/1.1\r\nHost: x.example\r\n\r\n"
    );
    assert_eq!(p.target, Some(Target::new(Scheme::Http, "x.example", 80)));
}

#[test]
fn unknown_and_unsupported_options_warn() {
    let p = paste("curl --frobnicate -n -Wq -T up.bin -d @body.json -b cookies.txt https://x.example/ https://y.example/");
    assert_eq!(p.warnings.len(), 7, "{:#?}", p.warnings);
    assert!(p.request.body() == b"@body.json");
    assert!(text(&p.request).starts_with("POST / HTTP/1.1\r\nHost: x.example\r\n"));
}

#[test]
fn ansi_c_binary_body() {
    let p = paste(r"curl --data-binary $'\x00\xff\r\n' http://x.example/");
    assert_eq!(p.request.body(), b"\x00\xff\r\n");
}

#[test]
fn curl_errors() {
    assert_eq!(parse_pasted("  \n "), Err(PasteError::Empty));
    assert_eq!(parse_pasted("hello world"), Err(PasteError::Unrecognised));
    assert_eq!(
        parse_pasted("Note: see below"),
        Err(PasteError::Unrecognised)
    );
    assert_eq!(parse_pasted("curl -s"), Err(PasteError::NoUrl));
    assert!(matches!(
        parse_pasted("curl ftp://x/"),
        Err(PasteError::BadUrl(_))
    ));
    assert!(matches!(
        parse_pasted("curl 'http://x/"),
        Err(PasteError::Shell(ShellError::Unterminated(_)))
    ));
    assert!(matches!(
        parse_pasted("curl http://a b:c/"),
        Ok(Pasted { .. })
    ));
    assert!(matches!(
        parse_pasted("curl http://:99/"),
        Err(PasteError::BadUrl(_))
    ));
    // Trailing value-taking option without a value.
    assert!(!paste("curl http://x/ -H").warnings.is_empty());
}

// ---- raw requests ----------------------------------------------------------

#[test]
fn raw_lf_head_is_normalised_and_body_untouched() {
    let body = b"line1\nline2\r\n\n\x00\xff";
    let mut input = b"\n\r\nPOST /x HTTP/1.1\nHost: a.example\nContent-Length: 17\n\n".to_vec();
    input.extend_from_slice(body);
    let p = parse_pasted(&input).unwrap();
    assert_eq!(p.format, PasteFormat::RawHttp);
    let mut expected =
        b"POST /x HTTP/1.1\r\nHost: a.example\r\nContent-Length: 17\r\n\r\n".to_vec();
    expected.extend_from_slice(body);
    assert_eq!(p.request.as_bytes(), expected.as_slice());
    assert_eq!(p.request.body(), body);
}

#[test]
fn raw_crlf_and_mixed_endings() {
    let p = paste("GET / HTTP/1.1\r\nHost: a.example\nX: 1\r\n\r\nbody\n");
    assert_eq!(
        text(&p.request),
        "GET / HTTP/1.1\r\nHost: a.example\r\nX: 1\r\n\r\nbody\n"
    );
    // A paste without a blank line gets one.
    let p = paste("\u{feff}GET / HTTP/1.1\nHost: a.example:8080\n\n\n");
    assert_eq!(
        text(&p.request),
        "GET / HTTP/1.1\r\nHost: a.example:8080\r\n\r\n\n"
    );
    let p = paste("GET / HTTP/1.1\nHost: a.example:8080");
    assert_eq!(
        text(&p.request),
        "GET / HTTP/1.1\r\nHost: a.example:8080\r\n\r\n"
    );
    assert_eq!(p.target, Some(Target::new(Scheme::Http, "a.example", 8080)));
}

#[test]
fn raw_target_inference() {
    let t = |s: &str| paste(s).target;
    assert_eq!(
        t("GET http://p.example:81/x HTTP/1.1\nHost: other\n\n"),
        Some(Target::new(Scheme::Http, "p.example", 81))
    );
    assert_eq!(
        t("GET / HTTP/1.1\nHost: a.example:443\n\n"),
        Some(Target::new(Scheme::Https, "a.example", 443))
    );
    assert_eq!(
        t("GET / HTTP/1.1\nHost: a.example\nOrigin: http://a.example\n\n"),
        Some(Target::new(Scheme::Http, "a.example", 80))
    );
    assert_eq!(
        t("GET / HTTP/1.1\nHost: a.example:9000\nReferer: http://a.example:9000/x\n\n"),
        Some(Target::new(Scheme::Http, "a.example", 9000))
    );
    // A referer on another host is no hint.
    let p = paste("GET / HTTP/1.1\nHost: a.example\nReferer: http://b.example/\n\n");
    assert_eq!(p.target, Some(Target::new(Scheme::Https, "a.example", 443)));
    assert_eq!(p.warnings.len(), 1);
    // QA-19: an explicit odd port with no other hint is guessed as plain
    // HTTP (a local dev server), still with a warning; HTTP/2 stays TLS.
    let p = paste("GET / HTTP/1.1\nHost: 127.0.0.1:3000\n\n");
    assert_eq!(p.target, Some(Target::new(Scheme::Http, "127.0.0.1", 3000)));
    assert_eq!(p.warnings, ["scheme guessed as http; check the target"]);
    let p = paste("GET / HTTP/1.1\nHost: a.example:9443\nOrigin: https://a.example:9443\n\n");
    assert_eq!(
        p.target,
        Some(Target::new(Scheme::Https, "a.example", 9443))
    );
    assert!(p.warnings.is_empty());
    // QA review: a TLS-like port (`*443`) is never guessed as plain http
    // (that would send cookies/tokens in clear text).
    for port in [4443u16, 6443, 9443, 10443] {
        let p = paste(&format!("GET / HTTP/1.1\nHost: k.example:{port}\n\n"));
        assert_eq!(
            p.target,
            Some(Target::new(Scheme::Https, "k.example", port)),
            "{port}"
        );
        assert_eq!(p.warnings, ["scheme guessed as https; check the target"]);
    }
    // The scheme guess is the first warning (the toast shows only that).
    let p = paste("GET /\nHost: 127.0.0.1:3000\n\n");
    assert_eq!(
        p.warnings.first().map(String::as_str),
        Some("scheme guessed as http; check the target"),
        "{:?}",
        p.warnings
    );
    let p = paste("GET / HTTP/2\nhost: a.example:3000\n\n");
    assert_eq!(
        p.target,
        Some(Target::new(Scheme::Https, "a.example", 3000))
    );
    assert!(p.warnings.is_empty());
    let p = paste("GET / HTTP/2\nhost: a.example\n\n");
    assert_eq!(p.target, Some(Target::new(Scheme::Https, "a.example", 443)));
    assert!(p.warnings.is_empty());
    let p = paste("GET /\n\n");
    assert_eq!(p.target, None);
    assert_eq!(p.warnings.len(), 2, "{:?}", p.warnings);
    let p = paste("GET / HTTP/1.1\nHost: a b\n\n");
    assert_eq!(p.target, None);
    assert_eq!(parse_pasted("GET"), Err(PasteError::Unrecognised));
    assert_eq!(parse_pasted("{\"a\": 1}"), Err(PasteError::Unrecognised));
}

// ---- to_curl ---------------------------------------------------------------

#[test]
fn to_curl_shape() {
    let req = HttpMessage::request(
        "POST /a?b=1 HTTP/1.1\r\nHost: x.example\r\nContent-Type: text/plain\r\nX-Q: it's\r\nX-E:\r\nContent-Length: 2\r\n\r\nhi",
    );
    let target = Target::new(Scheme::Https, "x.example", 443);
    assert_eq!(
        to_curl(&req, &target),
        "curl \\\n  'https://x.example/a?b=1' \\\n  -H 'Content-Type: text/plain' \\\n  -H 'X-Q: it'\\''s' \\\n  -H 'X-E;' \\\n  --data-raw 'hi'"
    );
    let req = HttpMessage::request("HEAD /../[x] HTTP/2\r\nhost: other\r\n\r\n");
    assert_eq!(
        to_curl(&req, &Target::new(Scheme::Http, "::1", 8080)),
        "curl \\\n  --http2 \\\n  -I \\\n  --globoff \\\n  --path-as-is \\\n  'http://[::1]:8080/../[x]' \\\n  -H 'host: other'"
    );
    let req = HttpMessage::request("DELETE http://p.example/z?q HTTP/1.0\r\n\r\n\x01");
    assert_eq!(
        to_curl(&req, &Target::new(Scheme::Http, "p.example", 80)),
        "curl \\\n  --http1.0 \\\n  -X 'DELETE' \\\n  'http://p.example/z?q' \\\n  -H 'Host:' \\\n  -H 'Content-Type:' \\\n  --data-raw $'\\x01'"
    );
}

/// What a request means, for round-trip comparison: `Content-Length` is
/// curl's to compute, so it is left out.
#[derive(Debug, PartialEq, Eq)]
struct Semantics {
    method: Vec<u8>,
    target: Vec<u8>,
    version: Option<crate::http::HttpVersion>,
    headers: Vec<(Vec<u8>, Vec<u8>)>,
    body: Vec<u8>,
}

fn semantics(m: &HttpMessage) -> Semantics {
    let line = m.request_line().unwrap();
    let mut headers: Vec<(Vec<u8>, Vec<u8>)> = m
        .headers()
        .iter()
        .map(|h| {
            (
                m.span_bytes(h.name).to_vec(),
                m.span_bytes(h.value).to_vec(),
            )
        })
        .filter(|(n, _)| !n.eq_ignore_ascii_case(b"content-length"))
        .collect();
    // Host goes first in a parsed curl request; order the rest as given.
    headers.sort_by_key(|(n, _)| !n.eq_ignore_ascii_case(b"host"));
    Semantics {
        method: m.span_bytes(line.method).to_vec(),
        target: line
            .target
            .map(|t| m.span_bytes(t).to_vec())
            .unwrap_or_default(),
        version: m.version(),
        headers,
        body: m.body().to_vec(),
    }
}

fn arb_target() -> impl Strategy<Value = Target> {
    (
        prop_oneof![Just(Scheme::Http), Just(Scheme::Https)],
        prop_oneof![
            "[a-z]{1,10}(\\.[a-z]{2,5})?",
            Just("127.0.0.1".to_owned()),
            Just("::1".to_owned())
        ],
        1u16..=65535,
    )
        .prop_map(|(s, h, p)| Target::new(s, h, p))
}

fn arb_request() -> impl Strategy<Value = (HttpMessage, Target)> {
    let method = prop_oneof![
        Just("GET".to_owned()),
        Just("POST".to_owned()),
        Just("PUT".to_owned()),
        Just("HEAD".to_owned()),
        Just("DELETE".to_owned()),
        "[A-Z]{3,8}",
    ];
    let path = "/[a-zA-Z0-9._~!$&'()*+,;=:@%/?\\[\\]{}-]{0,30}";
    let version = prop_oneof![Just("HTTP/1.1"), Just("HTTP/1.0"), Just("HTTP/2")];
    let header = ("[A-Za-z][A-Za-z0-9-]{0,12}", "[ -~\u{e9}\u{4e2d}]{0,24}")
        .prop_filter("special names", |(n, _)| {
            !["host", "content-length", "transfer-encoding"]
                .contains(&n.to_ascii_lowercase().as_str())
        })
        .prop_map(|(n, v)| (n, v.trim().to_owned()));
    let host = prop_oneof![
        Just(None),
        Just(Some(None)),
        "[a-z.:0-9]{1,15}".prop_map(|h| Some(Some(h)))
    ];
    (
        method,
        path,
        version,
        host,
        prop::collection::vec(header, 0..6),
        prop::collection::vec(any::<u8>(), 0..48),
        arb_target(),
    )
        .prop_map(|(method, path, version, host, headers, body, target)| {
            let mut raw = format!("{method} {path} {version}\r\n").into_bytes();
            match host {
                // No Host header at all.
                None => {}
                // Host matching the target.
                Some(None) => {
                    raw.extend_from_slice(format!("Host: {}\r\n", target.authority()).as_bytes())
                }
                Some(Some(h)) => raw.extend_from_slice(format!("Host: {h}\r\n").as_bytes()),
            }
            for (n, v) in headers {
                raw.extend_from_slice(format!("{n}: {v}\r\n").as_bytes());
            }
            raw.extend_from_slice(b"\r\n");
            raw.extend_from_slice(&body);
            (HttpMessage::request(raw), target)
        })
}

proptest! {
    #[test]
    fn to_curl_round_trips((req, target) in arb_request()) {
        let cmd = to_curl(&req, &target);
        let back = parse_pasted(&cmd).map_err(|e| TestCaseError::fail(format!("{e}\n{cmd}")))?;
        prop_assert_eq!(back.format, PasteFormat::Curl);
        prop_assert!(back.warnings.is_empty(), "{:?}\n{}", back.warnings, cmd);
        prop_assert_eq!(back.target.as_ref(), Some(&target), "{}", cmd);
        prop_assert_eq!(semantics(&back.request), semantics(&req), "{}", cmd);
    }

    #[test]
    fn parse_pasted_never_panics(input in prop::collection::vec(any::<u8>(), 0..200)) {
        let _ = parse_pasted(&input);
        let mut curl = b"curl ".to_vec();
        curl.extend_from_slice(&input);
        let _ = parse_pasted(&curl);
    }

    #[test]
    fn parse_pasted_never_panics_on_shellish_text(
        input in "curl[ a-zA-Z0-9'\"$\\\\^\\n\\r:/@=;&?{}-]{0,80}"
    ) {
        let _ = parse_pasted(&input);
    }
}
