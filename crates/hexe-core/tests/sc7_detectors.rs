//! SC7 tests first (plan `docs/design/scanner-checks-plan.md` §3 SC7, §8):
//! the SC7.c insertion detectors (nested encodings, JWT, XML, GraphQL,
//! multipart metadata) and the SC7.a registry merge.
//!
//! Per detector: discovery on representative requests (positive),
//! lookalikes that must **not** yield a point, hostile input (deep nesting,
//! huge or garbled tokens, non-UTF-8) that never panics and stays bounded,
//! and the round trip — placing a payload through a nested encoding
//! re-encodes through every layer, byte for byte.
//!
//! Defaults chosen for review are listed in
//! `docs/design/scanner-checks-sc7-baseline.md` (point names, contexts,
//! the `layered` list, the caps).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine as _;

use hexe_core::http::{HttpMessage, Span};
use hexe_core::insertion::{
    build_request, validate, BuildOptions, Context, DiscoverOptions, Encoding, InsertionPoint,
};
use hexe_core::plugin::{
    register_builtin_detectors, DetectedPoint, DetectedPoints, GraphqlDetector, InsertionDetector,
    InsertionDetectorMeta, JwtDetector, MultipartMetaDetector, NestedEncodingDetector,
    PluginRegistry, Registration, XmlDetector, API_VERSION, MAX_DETECTED_POINTS, MAX_NESTED_DEPTH,
};

// --- helpers -------------------------------------------------------------------

/// The reveal's discovery switches (header values on, Host on).
const OPTS: DiscoverOptions = DiscoverOptions {
    headers: true,
    host: true,
    structural: false,
};

/// How long one discovery of hostile input may take (debug build, loaded
/// box): generous, but a quadratic walk over a megabyte blows through it.
const BOUNDED: Duration = Duration::from_secs(5);

/// A registry with hexe's own detectors (kept alive by the handles).
fn registry() -> (PluginRegistry, Vec<Registration>) {
    let reg = PluginRegistry::new();
    let handles = register_builtin_detectors(&reg).expect("built-in detectors register");
    (reg, handles)
}

fn msg(raw: impl Into<Vec<u8>>) -> HttpMessage {
    HttpMessage::request(raw.into())
}

/// Every point the built-in detectors find, split as the registry splits.
fn discover(m: &HttpMessage) -> DetectedPoints {
    let (reg, _h) = registry();
    reg.discover_all_points(m, OPTS)
}

/// `points` and `layered` together.
fn all(m: &HttpMessage) -> Vec<InsertionPoint> {
    let d = discover(m);
    d.points.into_iter().chain(d.layered).collect()
}

fn listing(points: &[InsertionPoint]) -> String {
    points
        .iter()
        .map(|p| format!("{}#{}", p.context.taxonomy(), p.name))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The point with taxonomy `label` and name `name`, or a failure naming
/// what was found (the "no point" reason).
fn point(points: &[InsertionPoint], label: &str, name: &str) -> InsertionPoint {
    points
        .iter()
        .find(|p| p.context.taxonomy() == label && p.name == name)
        .cloned()
        .unwrap_or_else(|| {
            panic!(
                "no point `{label}#{name}` (SC7 detector not built?); found: [{}]",
                listing(points)
            )
        })
}

fn with_label<'a>(points: &'a [InsertionPoint], label: &str) -> Vec<&'a InsertionPoint> {
    points
        .iter()
        .filter(|p| p.context.taxonomy() == label)
        .collect()
}

/// Places `payload` at `p` in `m`.
fn place(m: &HttpMessage, p: &InsertionPoint, payload: &[u8]) -> Vec<u8> {
    build_request(m, &[(p, payload)], BuildOptions::default())
        .unwrap_or_else(|e| panic!("{}: build failed: {e}", p.name))
        .as_bytes()
        .to_vec()
}

/// The bytes after the head.
fn body_of(raw: &[u8]) -> Vec<u8> {
    let at = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map_or(raw.len(), |i| i + 4);
    raw[at..].to_vec()
}

/// The value of cookie `name` in a raw request.
fn cookie_of(raw: &[u8], name: &str) -> String {
    let text = String::from_utf8_lossy(raw);
    for line in text.split("\r\n") {
        let Some(v) = line
            .strip_prefix("Cookie:")
            .or_else(|| line.strip_prefix("cookie:"))
        else {
            continue;
        };
        for pair in v.split(';') {
            if let Some((n, val)) = pair.trim().split_once('=') {
                if n == name {
                    return val.to_owned();
                }
            }
        }
    }
    panic!("no cookie `{name}` in {text}");
}

/// The value of query parameter `name` (raw, as on the wire).
fn query_of(raw: &[u8], name: &str) -> String {
    let text = String::from_utf8_lossy(raw);
    let line = text.split("\r\n").next().unwrap_or_default();
    let target = line.split(' ').nth(1).unwrap_or_default();
    let query = target.split_once('?').map_or("", |(_, q)| q);
    for pair in query.split('&') {
        if let Some((n, v)) = pair.split_once('=') {
            if n == name {
                return v.to_owned();
            }
        }
    }
    panic!("no query parameter `{name}` in {line}");
}

fn pct_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 3 <= b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    out
}

/// Placing a layered point's own inner value rebuilds the template byte
/// for byte (the round trip of plan §8 `nested-encoding`).
fn assert_round_trip(m: &HttpMessage, p: &InsertionPoint) {
    let Encoding::Chain(c) = &p.encoding else {
        panic!(
            "{} ({}): a layered point carries a chain encoding, got {:?}",
            p.name,
            p.context.taxonomy(),
            p.encoding.label()
        );
    };
    let own = c.inner_value();
    assert!(
        !own.is_empty() || p.base_value.is_empty(),
        "{}: the chain's inner value is empty (stub?)",
        p.name
    );
    let out = place(m, p, &own);
    assert_eq!(
        String::from_utf8_lossy(&out),
        String::from_utf8_lossy(m.as_bytes()),
        "{}: placing its own value must rebuild the carrier byte for byte",
        p.name
    );
}

/// Every point resolves on its own (rule 7 per point); `points` is sorted
/// and pairwise non-overlapping; nothing exceeds the cap.
fn assert_rule7(m: &HttpMessage, d: &DetectedPoints) {
    let spans: Vec<Span> = d.points.iter().map(|p| p.span).collect();
    validate(m.as_bytes(), &spans).expect("`points` stays sorted and non-overlapping");
    for p in d.points.iter().chain(&d.layered) {
        assert!(p.matches(m), "{}: base value is not the template's", p.name);
        validate(m.as_bytes(), &[p.span]).expect("each point is valid on its own");
    }
}

/// Runs every SC7 detector directly on `raw` (no registry, no
/// containment): none may panic, each stays under the cap, and the whole
/// registry pass stays bounded in time.
fn assert_hostile_is_bounded(what: &str, raw: Vec<u8>) {
    let m = msg(raw);
    let detectors: Vec<Box<dyn InsertionDetector>> = vec![
        Box::new(NestedEncodingDetector::new()),
        Box::new(JwtDetector::new()),
        Box::new(XmlDetector::new()),
        Box::new(GraphqlDetector::new()),
        Box::new(MultipartMetaDetector::new()),
    ];
    for d in &detectors {
        let t = Instant::now();
        let found = d.detect(&m, OPTS);
        assert!(
            found.len() <= MAX_DETECTED_POINTS,
            "{what}: {} emitted {} points (cap {MAX_DETECTED_POINTS})",
            d.meta().id,
            found.len()
        );
        assert!(
            t.elapsed() < BOUNDED,
            "{what}: {} took {:?}",
            d.meta().id,
            t.elapsed()
        );
    }
    let t = Instant::now();
    let d = discover(&m);
    assert!(
        t.elapsed() < BOUNDED,
        "{what}: discovery took {:?}",
        t.elapsed()
    );
    assert_rule7(&m, &d);
    let (reg, _h) = registry();
    let _ = reg.discover_all_points(&m, OPTS);
    assert!(
        reg.take_faults().is_empty(),
        "{what}: a built-in detector panicked (contained, but a bug)"
    );
}

fn get_with_cookie(cookie: &str) -> Vec<u8> {
    format!("GET /api/1/account HTTP/1.1\r\nHost: shop.test\r\nCookie: {cookie}\r\n\r\n")
        .into_bytes()
}

fn post(path: &str, ctype: &str, body: &[u8]) -> Vec<u8> {
    let mut v = format!(
        "POST {path} HTTP/1.1\r\nHost: shop.test\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    v.extend_from_slice(body);
    v
}

// --- the detectors are registered like plugins (SC7.a) ---------------------------

#[test]
fn builtin_detectors_have_namespaced_ids_and_the_current_api() {
    let ids: Vec<String> = [
        NestedEncodingDetector::new().meta().clone(),
        JwtDetector::new().meta().clone(),
        XmlDetector::new().meta().clone(),
        GraphqlDetector::new().meta().clone(),
        MultipartMetaDetector::new().meta().clone(),
    ]
    .into_iter()
    .map(|m| {
        assert_eq!(m.api_version, API_VERSION, "{}", m.id);
        m.id
    })
    .collect();
    assert_eq!(
        ids,
        [
            "builtin.nested-encoding",
            "builtin.jwt",
            "builtin.xml",
            "builtin.graphql",
            "builtin.multipart-meta"
        ]
    );
    // Six registrations: the classic discovery plus the five SC7 detectors.
    let (_reg, handles) = registry();
    assert_eq!(handles.len(), 6);
}

#[test]
fn dropping_the_handles_removes_every_builtin_point() {
    let token = jwt(r#"{"alg":"HS256","typ":"JWT"}"#, CLAIMS);
    let m = msg(get_with_cookie(&format!("token={token}")));
    let (reg, handles) = registry();
    let before = reg.discover_all_points(&m, OPTS);
    assert!(
        !before.layered.is_empty(),
        "no layered point for a JWT cookie (SC7 detector not built?); points: [{}]",
        listing(&before.points)
    );
    drop(handles);
    let after = reg.discover_all_points(&m, OPTS);
    assert!(after.points.is_empty() && after.layered.is_empty());
}

// --- nested encodings ------------------------------------------------------------

const PREFS: &str = r#"{"lang":"en","theme":"dark"}"#;

#[test]
fn nested_base64_json_in_a_cookie_gets_inner_points() {
    let m = msg(get_with_cookie(&format!(
        "sid=hexeS3ss10n; prefs={}",
        STANDARD.encode(PREFS)
    )));
    let d = discover(&m);
    assert_rule7(&m, &d);
    for name in ["prefs>lang", "prefs>theme"] {
        let p = point(&d.layered, "cookie.value", name);
        assert!(matches!(p.encoding, Encoding::Chain(_)), "{name}");
        assert_round_trip(&m, &p);
    }
    // The carrier itself is still an ordinary cookie point.
    point(&d.points, "cookie.value", "prefs");
}

#[test]
fn nested_base64_json_placement_re_encodes_every_layer_byte_exact() {
    let m = msg(get_with_cookie(&format!(
        "prefs={}",
        STANDARD.encode(PREFS)
    )));
    let p = point(&all(&m), "cookie.value", "prefs>lang");
    let out = place(&m, &p, b"hexeN3st\"<");
    let want = STANDARD.encode(r#"{"lang":"hexeN3st\"<","theme":"dark"}"#);
    assert_eq!(cookie_of(&out, "prefs"), want);
}

#[test]
fn nested_url_encoded_json_in_a_query_parameter() {
    let raw = "GET /api/1/go?state=%7B%22next%22%3A%22%2Fhome%22%7D&x=1 HTTP/1.1\r\nHost: shop.test\r\n\r\n";
    let m = msg(raw);
    let p = point(&all(&m), "param.value", "state>next");
    assert_round_trip(&m, &p);
    let out = place(&m, &p, b"hexeN3st\"&x");
    let wire = query_of(&out, "state");
    assert_eq!(
        String::from_utf8_lossy(&pct_decode(&wire)),
        r#"{"next":"hexeN3st\"&x"}"#
    );
    // Still one parameter: nothing the payload carries splits the query.
    assert!(!wire.contains('"') && !wire.contains('&') && !wire.contains('{'));
    assert_eq!(query_of(&out, "x"), "1");
}

#[test]
fn nested_base64_form_blob_in_a_cookie() {
    let m = msg(get_with_cookie(&format!(
        "ctx={}",
        STANDARD.encode("a=1&b=two")
    )));
    let pts = all(&m);
    for name in ["ctx>a", "ctx>b"] {
        let p = point(&pts, "cookie.value", name);
        assert_round_trip(&m, &p);
    }
    let p = point(&pts, "cookie.value", "ctx>b");
    let out = place(&m, &p, b"hexe N&=");
    let decoded = STANDARD.decode(cookie_of(&out, "ctx")).unwrap();
    assert_eq!(String::from_utf8_lossy(&decoded), "a=1&b=hexe%20N%26%3D");
}

#[test]
fn nested_two_levels_decode_and_re_encode_through_both() {
    let inner = STANDARD.encode(r#"{"x":"y"}"#);
    let outer = format!(r#"{{"inner":"{inner}","k":"v"}}"#);
    let m = msg(get_with_cookie(&format!("c={}", STANDARD.encode(&outer))));
    let pts = all(&m);
    point(&pts, "cookie.value", "c>k");
    let p = point(&pts, "cookie.value", "c>inner>x");
    assert_round_trip(&m, &p);
    let out = place(&m, &p, b"hexeZ");
    let lvl1 = STANDARD.decode(cookie_of(&out, "c")).unwrap();
    let v: serde_json::Value = serde_json::from_slice(&lvl1).unwrap();
    let lvl2 = STANDARD.decode(v["inner"].as_str().unwrap()).unwrap();
    assert_eq!(String::from_utf8_lossy(&lvl2), r#"{"x":"hexeZ"}"#);
    assert_eq!(v["k"], "v");
}

#[test]
fn nested_depth_is_capped() {
    // Five base64(JSON) levels; at most MAX_NESTED_DEPTH are decoded.
    let mut doc = r#"{"v":"deep"}"#.to_owned();
    for _ in 0..5 {
        doc = format!(r#"{{"n":"{}"}}"#, STANDARD.encode(&doc));
    }
    let m = msg(get_with_cookie(&format!("c={}", STANDARD.encode(&doc))));
    let d = discover(&m);
    assert_rule7(&m, &d);
    assert!(
        d.layered.iter().any(|p| p.name.starts_with("c>")),
        "no nested point at all (SC7 detector not built?); found: [{}]",
        listing(&d.layered)
    );
    for p in &d.layered {
        assert!(
            p.name.matches('>').count() <= MAX_NESTED_DEPTH,
            "{}: deeper than {MAX_NESTED_DEPTH} levels",
            p.name
        );
    }
}

#[test]
fn nested_lookalikes_yield_no_inner_point() {
    let cases = [
        // base64 of plain text, of a bare number, of binary.
        format!("sid={}", STANDARD.encode("hello world")),
        format!("n={}", STANDARD.encode("123")),
        format!(
            "bin={}",
            STANDARD.encode([0u8, 159, 146, 150, 255, 254, 1, 2, 3])
        ),
        // An id that happens to be valid base64.
        "uid=abcd1234abcd1234".to_owned(),
        // A JSON string scalar, not an object or array.
        format!("s={}", STANDARD.encode("\"just a string\"")),
    ];
    for cookie in cases {
        let m = msg(get_with_cookie(&cookie));
        let d = discover(&m);
        assert!(
            d.layered.iter().all(|p| !p.name.contains('>')),
            "{cookie}: a lookalike got nested points: [{}]",
            listing(&d.layered)
        );
    }
    for q in ["q=red%20shoes", "q=%7Bnot%20json", "q=%5B1%2C2", "q=a%3Db"] {
        let raw = format!("GET /s?{q} HTTP/1.1\r\nHost: shop.test\r\n\r\n");
        let d = discover(&msg(raw));
        assert!(
            d.layered.iter().all(|p| !p.name.contains('>')),
            "{q}: a lookalike got nested points: [{}]",
            listing(&d.layered)
        );
    }
}

#[test]
fn a_jwt_is_not_read_as_a_nested_blob() {
    let token = jwt(r#"{"alg":"HS256"}"#, CLAIMS);
    let d = discover(&msg(get_with_cookie(&format!("token={token}"))));
    assert!(
        d.layered
            .iter()
            .all(|p| !(p.context == Context::CookieValue && p.name.starts_with("token>"))),
        "the JWT detector owns tokens: [{}]",
        listing(&d.layered)
    );
}

#[test]
fn nested_hostile_input_never_panics_and_stays_bounded() {
    let mut keys = String::from("{");
    for i in 0..100_000 {
        if i > 0 {
            keys.push(',');
        }
        keys.push_str(&format!("\"k{i}\":\"v\""));
    }
    keys.push('}');
    assert_hostile_is_bounded(
        "1 MiB base64 JSON",
        get_with_cookie(&format!("big={}", STANDARD.encode(&keys))),
    );
    assert_hostile_is_bounded(
        "100k-deep array",
        get_with_cookie(&format!("deep={}", STANDARD.encode("[".repeat(100_000)))),
    );
    let mut bad = b"{\"a\":\"".to_vec();
    bad.extend_from_slice(&[0xff, 0xfe, 0xc3, 0x28]);
    bad.extend_from_slice(b"\"}");
    assert_hostile_is_bounded(
        "non-UTF-8 inside the JSON",
        get_with_cookie(&format!("nu={}", STANDARD.encode(&bad))),
    );
    assert_hostile_is_bounded(
        "garbled base64 and percent escapes",
        get_with_cookie("g=e30=%ZZ%%===!!; h=%7B%22a%22%3A%22"),
    );
    let mut raw = get_with_cookie("x=");
    raw.truncate(raw.len() - 4);
    raw.extend_from_slice(&[0xff, 0x80, b'=', 0xfe]);
    raw.extend_from_slice(b"\r\n\r\n");
    assert_hostile_is_bounded("non-UTF-8 cookie bytes", raw);
}

#[test]
fn nested_points_where_the_value_is_not_utf8_still_round_trip() {
    let mut doc = b"{\"a\":\"".to_vec();
    doc.extend_from_slice(&[0xff, 0xfe]);
    doc.extend_from_slice(b"\",\"b\":\"ok\"}");
    let m = msg(get_with_cookie(&format!("nu={}", STANDARD.encode(&doc))));
    let pts = all(&m);
    let p = point(&pts, "cookie.value", "nu>b");
    assert_round_trip(&m, &p);
    for p in pts
        .iter()
        .filter(|p| matches!(p.encoding, Encoding::Chain(_)))
    {
        assert_round_trip(&m, p);
    }
}

// --- JWT -----------------------------------------------------------------------

const CLAIMS: &str = r#"{"sub":"alice","iat":1700000000,"exp":4102444800}"#;
const SIG: &str = "c2lnbmF0dXJlLWhleGU";

fn jwt(header: &str, claims: &str) -> String {
    format!(
        "{}.{}.{SIG}",
        URL_SAFE_NO_PAD.encode(header),
        URL_SAFE_NO_PAD.encode(claims)
    )
}

fn token_in(raw: &[u8]) -> String {
    let text = String::from_utf8_lossy(raw);
    text.split(|c: char| c == '=' || c.is_whitespace() || c == ';')
        .find(|t| t.matches('.').count() == 2 && t.ends_with(SIG))
        .unwrap_or_else(|| panic!("no token in {text}"))
        .to_owned()
}

#[test]
fn jwt_claims_in_a_cookie_are_points() {
    let token = jwt(r#"{"alg":"HS256","typ":"JWT"}"#, CLAIMS);
    let m = msg(get_with_cookie(&format!("token={token}")));
    let d = discover(&m);
    assert_rule7(&m, &d);
    for claim in ["sub", "iat", "exp"] {
        let p = point(&d.layered, "jwt.claim", claim);
        assert_eq!(p.context, Context::JwtClaim);
        assert_round_trip(&m, &p);
    }
    // Header parameters are points too, named `header.<key>`.
    point(&d.layered, "jwt.claim", "header.alg");
}

#[test]
fn jwt_in_an_authorization_bearer_header_is_found() {
    let token = jwt(r#"{"alg":"RS256"}"#, CLAIMS);
    let raw = format!(
        "GET /api/1/orders HTTP/1.1\r\nHost: shop.test\r\nAuthorization: Bearer {token}\r\n\r\n"
    );
    let m = msg(raw);
    let p = point(&all(&m), "jwt.claim", "exp");
    assert_round_trip(&m, &p);
}

#[test]
fn jwt_claim_placement_keeps_header_and_signature_byte_exact() {
    let header = r#"{"alg":"HS256","typ":"JWT"}"#;
    let token = jwt(header, CLAIMS);
    let m = msg(get_with_cookie(&format!("theme=dark; token={token}")));
    let pts = all(&m);

    let exp = point(&pts, "jwt.claim", "exp");
    let out = place(&m, &exp, b"1000000000");
    let t = token_in(&out);
    let parts: Vec<&str> = t.split('.').collect();
    assert_eq!(parts[0], URL_SAFE_NO_PAD.encode(header), "header segment");
    assert_eq!(parts[2], SIG, "signature segment kept");
    assert_eq!(
        String::from_utf8_lossy(&URL_SAFE_NO_PAD.decode(parts[1]).unwrap()),
        r#"{"sub":"alice","iat":1700000000,"exp":1000000000}"#
    );
    assert_eq!(cookie_of(&out, "theme"), "dark");

    let sub = point(&pts, "jwt.claim", "sub");
    let out = place(&m, &sub, b"hexeJ\"w");
    let t = token_in(&out);
    let claims = URL_SAFE_NO_PAD
        .decode(t.split('.').nth(1).unwrap())
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&claims),
        r#"{"sub":"hexeJ\"w","iat":1700000000,"exp":4102444800}"#
    );
}

#[test]
fn jwt_lookalikes_yield_no_claim_point() {
    let jwe = format!(
        "{}.{}.{}.{}.{}",
        URL_SAFE_NO_PAD.encode(r#"{"alg":"RSA-OAEP","enc":"A256GCM"}"#),
        "ZW5jcnlwdGVka2V5",
        "aXY",
        "Y2lwaGVydGV4dA",
        "dGFn"
    );
    let cases = [
        "version=1.2.3".to_owned(),
        "host=www.example.com".to_owned(),
        format!(
            "t={}.{}.{}",
            URL_SAFE_NO_PAD.encode("not json"),
            URL_SAFE_NO_PAD.encode("also not"),
            SIG
        ),
        format!("jwe={jwe}"),
        "file=report.final.pdf".to_owned(),
    ];
    for cookie in cases {
        let d = discover(&msg(get_with_cookie(&cookie)));
        let all: Vec<InsertionPoint> = d.points.into_iter().chain(d.layered).collect();
        assert!(
            with_label(&all, "jwt.claim").is_empty(),
            "{cookie}: a lookalike got claim points: [{}]",
            listing(&all)
        );
    }
    let raw = "GET / HTTP/1.1\r\nHost: shop.test\r\nAuthorization: Bearer opaque-token-123\r\n\r\n";
    assert!(with_label(&all(&msg(raw)), "jwt.claim").is_empty());
}

#[test]
fn jwt_hostile_input_never_panics_and_stays_bounded() {
    let mut many = String::from("{");
    for i in 0..10_000 {
        if i > 0 {
            many.push(',');
        }
        many.push_str(&format!("\"c{i}\":{i}"));
    }
    many.push('}');
    assert_hostile_is_bounded(
        "10k claims",
        get_with_cookie(&format!("token={}", jwt(r#"{"alg":"HS256"}"#, &many))),
    );
    assert_hostile_is_bounded(
        "1 MiB claim",
        get_with_cookie(&format!(
            "token={}",
            jwt(
                r#"{"alg":"HS256"}"#,
                &format!(r#"{{"sub":"{}"}}"#, "a".repeat(1 << 20))
            )
        )),
    );
    assert_hostile_is_bounded(
        "100k-deep claims",
        get_with_cookie(&format!(
            "token={}",
            jwt(r#"{"alg":"HS256"}"#, &"[".repeat(100_000))
        )),
    );
    let mut nu = b"{\"sub\":\"".to_vec();
    nu.extend_from_slice(&[0xff, 0xfe]);
    nu.extend_from_slice(b"\"}");
    assert_hostile_is_bounded(
        "non-UTF-8 claim",
        get_with_cookie(&format!(
            "token={}.{}.{SIG}",
            URL_SAFE_NO_PAD.encode(r#"{"alg":"HS256"}"#),
            URL_SAFE_NO_PAD.encode(&nu)
        )),
    );
    assert_hostile_is_bounded("empty segments", get_with_cookie("token=..; t2=a..b"));
    assert_hostile_is_bounded(
        "2 MiB of dots",
        format!(
            "GET / HTTP/1.1\r\nHost: shop.test\r\nAuthorization: Bearer {}\r\n\r\n",
            ".".repeat(2 << 20)
        )
        .into_bytes(),
    );
}

// --- XML -----------------------------------------------------------------------

const ORDER_XML: &str =
    r#"<?xml version="1.0" encoding="UTF-8"?><order id="7"><item>book</item><qty>2</qty></order>"#;

/// The unescaped text of the first `<tag>` element in `xml`.
fn xml_text(xml: &[u8], tag: &str) -> Option<String> {
    use quick_xml::events::Event;
    let mut r = quick_xml::Reader::from_reader(xml);
    let mut buf = Vec::new();
    let mut inside = false;
    let mut out = String::new();
    loop {
        match r.read_event_into(&mut buf).ok()? {
            Event::Start(e) if e.name().as_ref() == tag.as_bytes() => inside = true,
            Event::End(e) if inside && e.name().as_ref() == tag.as_bytes() => return Some(out),
            Event::Text(t) if inside => out.push_str(&t.unescape().ok()?),
            Event::CData(t) if inside => out.push_str(&String::from_utf8_lossy(&t)),
            Event::Eof => return None,
            _ => {}
        }
        buf.clear();
    }
}

/// The unescaped value of attribute `attr` on the first `<tag>`.
fn xml_attr(xml: &[u8], tag: &str, attr: &str) -> Option<String> {
    use quick_xml::events::Event;
    let mut r = quick_xml::Reader::from_reader(xml);
    let mut buf = Vec::new();
    loop {
        match r.read_event_into(&mut buf).ok()? {
            Event::Start(e) | Event::Empty(e) if e.name().as_ref() == tag.as_bytes() => {
                for a in e.attributes().flatten() {
                    if a.key.as_ref() == attr.as_bytes() {
                        return Some(a.unescape_value().ok()?.into_owned());
                    }
                }
                return None;
            }
            Event::Eof => return None,
            _ => {}
        }
        buf.clear();
    }
}

#[test]
fn xml_text_and_attribute_points() {
    let m = msg(post(
        "/api/1/orders",
        "application/xml",
        ORDER_XML.as_bytes(),
    ));
    let d = discover(&m);
    assert_rule7(&m, &d);
    let item = point(&d.points, "body.xml.text", "item");
    assert_eq!(item.base_value, b"book");
    let qty = point(&d.points, "body.xml.text", "qty");
    assert_eq!(qty.base_value, b"2");
    let id = point(&d.points, "body.xml.attr", "order@id");
    assert_eq!(id.base_value, b"7");
}

#[test]
fn xml_placement_escapes_for_text_and_attributes() {
    let m = msg(post(
        "/api/1/orders",
        "application/xml",
        ORDER_XML.as_bytes(),
    ));
    let pts = all(&m);
    let payload = "hexeX<m&l\"'>";
    let out = place(
        &m,
        &point(&pts, "body.xml.text", "item"),
        payload.as_bytes(),
    );
    let body = body_of(&out);
    assert_eq!(xml_text(&body, "item").as_deref(), Some(payload));
    assert_eq!(xml_text(&body, "qty").as_deref(), Some("2"));
    let out = place(
        &m,
        &point(&pts, "body.xml.attr", "order@id"),
        payload.as_bytes(),
    );
    let body = body_of(&out);
    assert_eq!(xml_attr(&body, "order", "id").as_deref(), Some(payload));
    assert_eq!(xml_text(&body, "item").as_deref(), Some("book"));
}

#[test]
fn xml_prolog_point_sits_before_the_root_element() {
    let m = msg(post(
        "/api/1/orders",
        "application/xml",
        ORDER_XML.as_bytes(),
    ));
    let raw = m.as_bytes();
    let body_at = raw.len() - ORDER_XML.len();
    let p = point(&all(&m), "body.xml.prolog", "prolog");
    assert!(
        p.span.is_empty(),
        "the prolog point inserts, it replaces nothing"
    );
    let decl_end = body_at + ORDER_XML.find("?>").unwrap() + 2;
    let root = body_at + ORDER_XML.find("<order").unwrap();
    assert!(
        (decl_end..=root).contains(&p.span.start),
        "prolog point at {} is not between the declaration ({decl_end}) and the root ({root})",
        p.span.start
    );
    // Without a declaration it is the start of the body.
    let bare = r#"<order id="7"><item>book</item></order>"#;
    let m = msg(post("/api/1/orders", "text/xml", bare.as_bytes()));
    let p = point(&all(&m), "body.xml.prolog", "prolog");
    assert_eq!(p.span.start, m.as_bytes().len() - bare.len());
}

#[test]
fn xml_variants_soap_and_plus_xml_types() {
    let soap = r#"<?xml version="1.0"?><soap:Envelope xmlns:soap="http://www.w3.org/2003/05/soap-envelope"><soap:Body><GetPrice><Item>Apple</Item></GetPrice></soap:Body></soap:Envelope>"#;
    for ctype in [
        "application/soap+xml; charset=utf-8",
        "text/xml",
        "application/atom+xml",
        "application/vnd.hexe.order+xml",
    ] {
        let m = msg(post("/ws/1/price", ctype, soap.as_bytes()));
        let p = point(&all(&m), "body.xml.text", "Item");
        assert_eq!(p.base_value, b"Apple", "{ctype}");
    }
}

#[test]
fn xml_lookalikes_yield_no_xml_point() {
    let cases: [(&str, &[u8]); 4] = [
        (
            "text/html",
            b"<html><body><p>Hello <b>there</b></p></body></html>",
        ),
        ("application/json", br#"{"note":"<b>bold</b>","x":"<a>"}"#),
        ("text/plain", b"<oops this is not xml"),
        (
            "application/x-www-form-urlencoded",
            b"xml=%3Ca%3Eb%3C%2Fa%3E",
        ),
    ];
    for (ctype, body) in cases {
        let pts = all(&msg(post("/x", ctype, body)));
        for label in ["body.xml.text", "body.xml.attr", "body.xml.prolog"] {
            assert!(
                with_label(&pts, label).is_empty(),
                "{ctype}: a lookalike got {label} points: [{}]",
                listing(&pts)
            );
        }
    }
}

#[test]
fn xml_hostile_input_never_panics_and_stays_bounded() {
    let deep = format!("{}x{}", "<a>".repeat(100_000), "</a>".repeat(100_000));
    assert_hostile_is_bounded(
        "100k-deep elements",
        post("/x", "application/xml", deep.as_bytes()),
    );
    let wide: String = (0..50_000)
        .map(|i| format!("<i n=\"{i}\">{i}</i>"))
        .collect();
    assert_hostile_is_bounded(
        "50k elements",
        post("/x", "application/xml", format!("<r>{wide}</r>").as_bytes()),
    );
    assert_hostile_is_bounded(
        "1 MiB attribute",
        post(
            "/x",
            "application/xml",
            format!("<r a=\"{}\"/>", "v".repeat(1 << 20)).as_bytes(),
        ),
    );
    let mut nu = b"<r><t>".to_vec();
    nu.extend_from_slice(&[0xff, 0xfe, 0x80]);
    nu.extend_from_slice(b"</t></r>");
    assert_hostile_is_bounded("non-UTF-8 text", post("/x", "application/xml", &nu));
    assert_hostile_is_bounded(
        "unclosed",
        post("/x", "application/xml", b"<r><t a=\"1><u>"),
    );
}

#[test]
fn xml_entities_are_never_expanded() {
    // An entity-expansion-shaped DTD (the classic parser-DoS document):
    // the detector must read it as written, never expand it.
    let mut dtd = String::from("<?xml version=\"1.0\"?><!DOCTYPE r [<!ENTITY e0 \"hexe\">");
    for i in 1..10 {
        let prev = format!("&e{};", i - 1).repeat(10);
        dtd.push_str(&format!("<!ENTITY e{i} \"{prev}\">"));
    }
    dtd.push_str("]><r><t>&e9;</t></r>");
    let m = msg(post("/x", "application/xml", dtd.as_bytes()));
    let t = Instant::now();
    let pts = all(&m);
    assert!(t.elapsed() < BOUNDED);
    for p in &pts {
        assert!(
            p.base_value.len() <= dtd.len(),
            "{}: an expanded value",
            p.name
        );
    }
    assert_hostile_is_bounded("entity DTD", m.as_bytes().to_vec());
}

// --- GraphQL -------------------------------------------------------------------

const GQL: &str = r#"query Q { user(id: 5) { name orders(first: 10, status: "open") { id } } }"#;

fn gql_json(doc: &str) -> Vec<u8> {
    let body = serde_json::json!({ "query": doc, "variables": {} }).to_string();
    post("/graphql", "application/json", body.as_bytes())
}

fn query_doc(raw: &[u8]) -> String {
    let v: serde_json::Value =
        serde_json::from_slice(&body_of(raw)).expect("the body is still JSON");
    v["query"].as_str().expect("query is a string").to_owned()
}

#[test]
fn graphql_argument_literals_in_a_json_body_are_points() {
    let m = msg(gql_json(GQL));
    let d = discover(&m);
    assert_rule7(&m, &d);
    for name in ["user.id", "orders.first", "orders.status"] {
        let p = point(&d.layered, "graphql.field", name);
        assert_eq!(p.context, Context::GraphqlField);
        assert_round_trip(&m, &p);
    }
    // The `query` member is still an ordinary JSON value point.
    point(&d.points, "body.json.value", "query");
}

#[test]
fn graphql_placement_escapes_for_graphql_then_json() {
    let m = msg(gql_json(GQL));
    let pts = all(&m);
    let out = place(&m, &point(&pts, "graphql.field", "user.id"), b"6");
    assert!(
        query_doc(&out).contains("user(id: 6)"),
        "{}",
        query_doc(&out)
    );
    let out = place(
        &m,
        &point(&pts, "graphql.field", "orders.status"),
        b"hexe\"G\\",
    );
    let doc = query_doc(&out);
    assert!(doc.contains(r#"status: "hexe\"G\\""#), "{doc}");
    assert!(doc.contains("first: 10"), "{doc}");
}

#[test]
fn graphql_other_carriers() {
    let m = msg(post("/graphql", "application/graphql", GQL.as_bytes()));
    point(&all(&m), "graphql.field", "orders.first");
    let raw = "GET /graphql?query=%7Buser(id%3A5)%7Bname%7D%7D HTTP/1.1\r\nHost: shop.test\r\n\r\n";
    let m = msg(raw);
    let p = point(&all(&m), "graphql.field", "user.id");
    assert_round_trip(&m, &p);
}

#[test]
fn graphql_variables_are_not_literals() {
    let m = msg(gql_json("query Q($id: ID!) { user(id: $id) { name } }"));
    let pts = all(&m);
    assert!(
        pts.iter()
            .all(|p| !(p.context == Context::GraphqlField && p.name == "user.id")),
        "a variable reference is not a literal: [{}]",
        listing(&pts)
    );
}

#[test]
fn graphql_lookalikes_yield_no_field_point() {
    let cases = [
        post(
            "/search",
            "application/json",
            br#"{"query":"red shoes size(42)"}"#,
        ),
        post(
            "/search",
            "application/json",
            br#"{"query":"SELECT count(1) FROM t"}"#,
        ),
        b"GET /search?query=hello HTTP/1.1\r\nHost: shop.test\r\n\r\n".to_vec(),
        post("/x", "text/plain", GQL.as_bytes()),
    ];
    for raw in cases {
        let pts = all(&msg(raw.clone()));
        assert!(
            with_label(&pts, "graphql.field").is_empty(),
            "{}: a lookalike got graphql points: [{}]",
            String::from_utf8_lossy(&raw).lines().next().unwrap_or(""),
            listing(&pts)
        );
    }
}

#[test]
fn graphql_hostile_input_never_panics_and_stays_bounded() {
    let deep = format!("{}x{}", "{a".repeat(100_000), "}".repeat(100_000));
    assert_hostile_is_bounded("100k-deep selections", gql_json(&deep));
    let wide: String = (0..50_000).map(|i| format!("f{i}(a: {i}) ")).collect();
    assert_hostile_is_bounded("50k arguments", gql_json(&format!("{{ {wide} }}")));
    assert_hostile_is_bounded("unterminated string", gql_json("{ user(name: \"abc"));
    assert_hostile_is_bounded(
        "1 MiB string literal",
        gql_json(&format!(
            "{{ user(name: \"{}\") {{ id }} }}",
            "a".repeat(1 << 20)
        )),
    );
    let mut nu = b"{ user(name: \"".to_vec();
    nu.extend_from_slice(&[0xff, 0xfe]);
    nu.extend_from_slice(b"\") { id } }");
    assert_hostile_is_bounded(
        "non-UTF-8 document",
        post("/graphql", "application/graphql", &nu),
    );
}

// --- multipart metadata ----------------------------------------------------------

const BOUNDARY: &str = "hexeBoundary7";

fn upload_body(filename: &str, ctype: &str) -> Vec<u8> {
    let mut b = format!(
        "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"note\"\r\n\r\nhello\r\n\
         --{BOUNDARY}\r\nContent-Disposition: form-data; name=\"avatar\"; filename=\"{filename}\"\r\n\
         Content-Type: {ctype}\r\n\r\n"
    )
    .into_bytes();
    b.extend_from_slice(b"\x89PNG\r\n\x1a\nhexe-image-bytes");
    b.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    b
}

fn upload(filename: &str, ctype: &str) -> Vec<u8> {
    post(
        "/api/1/avatar",
        &format!("multipart/form-data; boundary={BOUNDARY}"),
        &upload_body(filename, ctype),
    )
}

/// The header lines of the `avatar` part.
fn avatar_headers(raw: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(raw).into_owned();
    let part = text
        .split(&format!("--{BOUNDARY}"))
        .find(|p| p.contains("name=\"avatar\""))
        .unwrap_or_else(|| panic!("no avatar part in {text}"))
        .to_owned();
    let head = part.split("\r\n\r\n").next().unwrap_or_default();
    head.split("\r\n")
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect()
}

#[test]
fn multipart_filename_and_type_are_points() {
    let m = msg(upload("me.png", "image/png"));
    let d = discover(&m);
    assert_rule7(&m, &d);
    let f = point(&d.points, "body.multipart.filename", "avatar");
    assert_eq!(f.base_value, b"me.png");
    let t = point(&d.points, "body.multipart.type", "avatar");
    assert_eq!(t.base_value, b"image/png");
    // A part without a filename has neither.
    let all = all(&m);
    assert!(all
        .iter()
        .all(|p| !(p.name == "note" && p.context.taxonomy().starts_with("body.multipart.f"))));
    assert!(all
        .iter()
        .all(|p| !(p.name == "note" && p.context.taxonomy() == "body.multipart.type")));
    // The part bodies are still points beside them.
    point(&d.points, "body.multipart.value", "avatar");
}

#[test]
fn multipart_placement_never_adds_a_header_line() {
    let m = msg(upload("me.png", "image/png"));
    let pts = all(&m);
    let f = point(&pts, "body.multipart.filename", "avatar");
    let out = place(&m, &f, b"hexeF\"x\r\nX-Hexe-Injected: 1\r\n.txt");
    let lines = avatar_headers(&out);
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(
        lines[0].starts_with("Content-Disposition: form-data;"),
        "{lines:?}"
    );
    assert!(lines[0].contains("filename="), "{lines:?}");
    assert!(lines.iter().all(|l| !l.starts_with("X-Hexe-Injected")));

    let out = place(&m, &f, b"hexeF1l3.txt");
    assert!(avatar_headers(&out)[0].contains("filename=\"hexeF1l3.txt\""));

    let t = point(&pts, "body.multipart.type", "avatar");
    let out = place(&m, &t, b"text/html");
    assert_eq!(avatar_headers(&out)[1], "Content-Type: text/html");
    let out = place(&m, &t, b"text/plain\r\nX-Hexe-Injected: 1");
    let lines = avatar_headers(&out);
    assert_eq!(lines.len(), 2, "{lines:?}");
}

#[test]
fn multipart_lookalikes_yield_no_meta_point() {
    let form = post(
        "/x",
        "application/x-www-form-urlencoded",
        b"filename=me.png&type=image%2Fpng",
    );
    // A part whose *content* mentions a filename (not its headers).
    let text_part = format!(
        "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"doc\"\r\n\r\n\
         Content-Disposition: form-data; name=\"x\"; filename=\"fake.png\"\r\n\r\n--{BOUNDARY}--\r\n"
    )
    .into_bytes();
    let in_content = post(
        "/x",
        &format!("multipart/form-data; boundary={BOUNDARY}"),
        &text_part,
    );
    for raw in [form, in_content] {
        let pts = all(&msg(raw.clone()));
        for label in ["body.multipart.filename", "body.multipart.type"] {
            assert!(
                with_label(&pts, label).is_empty(),
                "a lookalike got {label} points: [{}]",
                listing(&pts)
            );
        }
    }
}

#[test]
fn multipart_hostile_input_never_panics_and_stays_bounded() {
    let mut many = Vec::new();
    for i in 0..10_000 {
        many.extend_from_slice(
            format!(
                "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"f{i}\"; filename=\"{i}.png\"\r\nContent-Type: image/png\r\n\r\nx\r\n"
            )
            .as_bytes(),
        );
    }
    many.extend_from_slice(format!("--{BOUNDARY}--\r\n").as_bytes());
    assert_hostile_is_bounded(
        "10k file parts",
        post(
            "/x",
            &format!("multipart/form-data; boundary={BOUNDARY}"),
            &many,
        ),
    );
    assert_hostile_is_bounded(
        "no boundary parameter",
        post(
            "/x",
            "multipart/form-data",
            &upload_body("a.png", "image/png"),
        ),
    );
    let mut nu = upload_body("x", "image/png");
    let at = nu.windows(12).position(|w| w == b"filename=\"x\"").unwrap() + 10;
    nu.splice(at..at + 1, [0xff, 0xfe, 0x22, 0x80]);
    assert_hostile_is_bounded(
        "non-UTF-8 filename",
        post(
            "/x",
            &format!("multipart/form-data; boundary={BOUNDARY}"),
            &nu,
        ),
    );
    assert_hostile_is_bounded("1 MiB filename", upload(&"n".repeat(1 << 20), "image/png"));
}

// --- SC7.a: the merge ------------------------------------------------------------

struct FixedDetector {
    meta: InsertionDetectorMeta,
    points: Vec<DetectedPoint>,
}

impl InsertionDetector for FixedDetector {
    fn meta(&self) -> &InsertionDetectorMeta {
        &self.meta
    }
    fn detect(&self, _r: &HttpMessage, _o: DiscoverOptions) -> Vec<DetectedPoint> {
        self.points.clone()
    }
}

struct PanickingDetector {
    meta: InsertionDetectorMeta,
}

impl InsertionDetector for PanickingDetector {
    fn meta(&self) -> &InsertionDetectorMeta {
        &self.meta
    }
    fn detect(&self, _r: &HttpMessage, _o: DiscoverOptions) -> Vec<DetectedPoint> {
        panic!("hexe test detector panics on purpose");
    }
}

fn meta(id: &str) -> InsertionDetectorMeta {
    InsertionDetectorMeta {
        id: id.to_owned(),
        name: id.to_owned(),
        api_version: API_VERSION,
    }
}

fn span_of(m: &HttpMessage, needle: &[u8]) -> Span {
    let at = m
        .as_bytes()
        .windows(needle.len())
        .position(|w| w == needle)
        .unwrap();
    Span::new(at, at + needle.len())
}

#[test]
fn merge_points_equal_discover_insertion_points() {
    let token = jwt(r#"{"alg":"HS256"}"#, CLAIMS);
    let m = msg(get_with_cookie(&format!(
        "token={token}; prefs={}",
        STANDARD.encode(PREFS)
    )));
    let (reg, _h) = registry();
    let d = reg.discover_all_points(&m, OPTS);
    assert_eq!(d.points, reg.discover_insertion_points(&m, OPTS));
    assert_rule7(&m, &d);
    // Both kinds of layered point are present, and only chain-encoded
    // points are layered.
    assert!(
        !with_label(&d.layered, "jwt.claim").is_empty(),
        "no JWT claim point (SC7 detector not built?): [{}]",
        listing(&d.layered)
    );
    assert!(d.layered.iter().any(|p| p.name.starts_with("prefs>")));
    assert!(d
        .layered
        .iter()
        .all(|p| matches!(p.encoding, Encoding::Chain(_))));
    assert!(d
        .points
        .iter()
        .all(|p| !matches!(p.encoding, Encoding::Chain(_))));
}

#[test]
fn merge_drops_a_plugin_point_overlapping_a_builtin_one() {
    let m = msg("GET /a?q=hello HTTP/1.1\r\nHost: shop.test\r\n\r\n");
    let (reg, _h) = registry();
    let overlap = DetectedPoint::new(
        span_of(&m, b"q=hello"),
        Context::Plugin("vendor.pair".into()),
        "pair",
    );
    let _p = reg
        .register_insertion_detector(
            "vendor.overlap",
            Arc::new(FixedDetector {
                meta: meta("vendor.overlap"),
                points: vec![overlap],
            }),
        )
        .unwrap();
    let d = reg.discover_all_points(&m, OPTS);
    assert_rule7(&m, &d);
    // Default for review (QA-2802): on an overlap the built-in point wins,
    // whatever the span order; a plugin cannot hide a built-in point by
    // emitting a wider span that starts earlier.
    point(&d.points, "param.value", "q");
    assert!(d.points.iter().all(|p| p.name != "pair"));
    // A plain point that overlaps is dropped, not promoted to `layered`.
    assert!(d.layered.iter().all(|p| p.name != "pair"));
}

#[test]
fn merge_keeps_a_plugin_point_that_fits_and_a_plugin_layered_point() {
    let m = msg("GET /a?q=hello HTTP/1.1\r\nHost: shop.test\r\nX-Trace: t-1\r\n\r\n");
    let (reg, _h) = registry();
    // A vendor point on its own bytes (the method token).
    let own = DetectedPoint::new(
        span_of(&m, b"GET"),
        Context::Plugin("vendor.verb".into()),
        "verb",
    );
    // A vendor layered point over the q value: chain-encoded, so it may
    // overlap the built-in `q` point.
    let span = span_of(&m, b"hello");
    let chain = Encoding::Chain(Box::new(hexe_core::insertion::ChainEncoding {
        inner: b"hello".to_vec(),
        start: 0,
        end: 5,
        inner_encoding: Encoding::None,
        layers: hexe_core::transmuter::Chain::new(Vec::new()),
    }));
    let layered = DetectedPoint::new(span, Context::Plugin("vendor.inner".into()), "q>inner")
        .with_encoding(chain);
    let _p = reg
        .register_insertion_detector(
            "vendor.fit",
            Arc::new(FixedDetector {
                meta: meta("vendor.fit"),
                points: vec![own, layered],
            }),
        )
        .unwrap();
    let d = reg.discover_all_points(&m, OPTS);
    assert_rule7(&m, &d);
    point(&d.points, "vendor.verb", "verb");
    point(&d.points, "param.value", "q");
    point(&d.layered, "vendor.inner", "q>inner");
}

#[test]
fn merge_contains_a_panicking_detector() {
    let token = jwt(r#"{"alg":"HS256"}"#, CLAIMS);
    let m = msg(get_with_cookie(&format!("token={token}")));
    let (reg, _h) = registry();
    let _p = reg
        .register_insertion_detector(
            "vendor.boom",
            Arc::new(PanickingDetector {
                meta: meta("vendor.boom"),
            }),
        )
        .unwrap();
    let d = reg.discover_all_points(&m, OPTS);
    assert!(
        reg.is_disabled("vendor.boom"),
        "the panicking plugin is disabled"
    );
    let faults = reg.take_faults();
    assert!(faults.iter().any(|f| f.plugin_id == "vendor.boom"));
    // The built-ins still ran.
    point(&d.points, "cookie.value", "token");
    point(&d.layered, "jwt.claim", "exp");
}

#[test]
fn merge_skips_an_out_of_bounds_plugin_point() {
    let m = msg("GET /a?q=hello HTTP/1.1\r\nHost: shop.test\r\n\r\n");
    let (reg, _h) = registry();
    let len = m.as_bytes().len();
    // Between the CR and the LF of the request line (not a boundary).
    let cr = span_of(&m, b"\r\n").start;
    let _p = reg
        .register_insertion_detector(
            "vendor.oob",
            Arc::new(FixedDetector {
                meta: meta("vendor.oob"),
                points: vec![
                    DetectedPoint::new(Span::new(len, len + 9), Context::Custom, "past-end"),
                    DetectedPoint::new(Span::new(cr + 1, cr + 2), Context::Custom, "splits-crlf"),
                ],
            }),
        )
        .unwrap();
    let d = reg.discover_all_points(&m, OPTS);
    assert_rule7(&m, &d);
    let kept: Vec<&InsertionPoint> = d
        .points
        .iter()
        .chain(&d.layered)
        .filter(|p| p.name == "past-end" || p.name == "splits-crlf")
        .collect();
    assert!(kept.is_empty(), "invalid plugin points kept: {kept:?}");
    point(&d.points, "param.value", "q");
}

// --- SC7 review regressions ------------------------------------------------------

/// A plugin layered point over `span` whose chain claims `inner` and has no
/// layers (so it rebuilds the carrier only when `inner` is its bytes).
fn plugin_layered(span: Span, inner: &[u8], name: &str) -> DetectedPoint {
    let chain = Encoding::Chain(Box::new(hexe_core::insertion::ChainEncoding {
        inner: inner.to_vec(),
        start: 0,
        end: inner.len(),
        inner_encoding: Encoding::None,
        layers: hexe_core::transmuter::Chain::new(Vec::new()),
    }));
    DetectedPoint::new(span, Context::Plugin("vendor.inner".into()), name).with_encoding(chain)
}

/// SC7 review S4: the merge keeps a plugin's layered point only when its
/// chain rebuilds the carrier byte for byte (`apply(inner) == base`): a
/// chain that would send other bytes than the request holds is dropped.
#[test]
fn merge_drops_a_plugin_chain_that_does_not_rebuild_its_carrier() {
    let m = msg("GET /a?q=hello&r=world HTTP/1.1\r\nHost: shop.test\r\n\r\n");
    let (reg, _h) = registry();
    let good = plugin_layered(span_of(&m, b"hello"), b"hello", "q>good");
    let bad = plugin_layered(span_of(&m, b"world"), b"other", "r>bad");
    let _p = reg
        .register_insertion_detector(
            "vendor.chain",
            Arc::new(FixedDetector {
                meta: meta("vendor.chain"),
                points: vec![good, bad],
            }),
        )
        .unwrap();
    let d = reg.discover_all_points(&m, OPTS);
    point(&d.layered, "vendor.inner", "q>good");
    assert!(
        d.layered.iter().all(|p| p.name != "r>bad"),
        "a chain that does not rebuild its carrier is kept"
    );
}

/// SC7 review S4: a plugin's layered point over a carrier above the
/// layered-carrier cap (16 KiB, plan §28) is dropped like hexe's own.
#[test]
fn merge_drops_a_plugin_chain_over_the_carrier_cap() {
    let big = "a".repeat(20 * 1024);
    let m = msg(format!(
        "GET /a?q={big} HTTP/1.1\r\nHost: shop.test\r\n\r\n"
    ));
    let (reg, _h) = registry();
    let huge = plugin_layered(span_of(&m, big.as_bytes()), big.as_bytes(), "q>huge");
    let _p = reg
        .register_insertion_detector(
            "vendor.huge",
            Arc::new(FixedDetector {
                meta: meta("vendor.huge"),
                points: vec![huge],
            }),
        )
        .unwrap();
    let d = reg.discover_all_points(&m, OPTS);
    assert!(
        d.layered.iter().all(|p| p.name != "q>huge"),
        "a plugin chain over a 20 KiB carrier is kept"
    );
}

// --- phase 4: adversarial plugin input to the merge ------------------------------

fn vendor(reg: &PluginRegistry, id: &str, points: Vec<DetectedPoint>) -> Registration {
    reg.register_insertion_detector(
        id,
        Arc::new(FixedDetector {
            meta: meta(id),
            points,
        }),
    )
    .unwrap()
}

fn from_vendor<'a>(points: &'a [InsertionPoint], label: &str) -> Vec<&'a InsertionPoint> {
    points
        .iter()
        .filter(|p| p.context.taxonomy() == label)
        .collect()
}

/// A plugin that floods the merge is held to the per-detector cap, fast.
#[test]
fn a_flooding_plugin_is_held_to_the_cap() {
    let body = "a".repeat(20_000);
    let m = msg(format!(
        "POST /a HTTP/1.1\r\nHost: shop.test\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    ));
    let start = m.as_bytes().len() - body.len();
    let flood: Vec<DetectedPoint> = (0..body.len())
        .map(|i| {
            DetectedPoint::new(
                Span::new(start + i, start + i + 1),
                Context::Plugin("vendor.flood".into()),
                format!("b{i}"),
            )
        })
        .collect();
    let (reg, _h) = registry();
    let _p = vendor(&reg, "vendor.flood", flood);
    let t = Instant::now();
    let d = reg.discover_all_points(&m, OPTS);
    assert!(t.elapsed() < BOUNDED, "merge took {:?}", t.elapsed());
    assert_rule7(&m, &d);
    let kept = from_vendor(&d.points, "vendor.flood").len();
    assert!(
        kept <= MAX_DETECTED_POINTS,
        "{kept} flood points kept (cap {MAX_DETECTED_POINTS})"
    );
}

/// A plugin chain whose inner range lies outside its own inner bytes (or
/// is reversed) is dropped, never sliced.
#[test]
fn a_plugin_chain_with_a_bad_inner_range_is_dropped() {
    let m = msg("GET /a?q=hello&r=world HTTP/1.1\r\nHost: shop.test\r\n\r\n");
    let bad = |span: Span, start: usize, end: usize, name: &str| {
        let chain = Encoding::Chain(Box::new(hexe_core::insertion::ChainEncoding {
            inner: span_bytes(&m, span),
            start,
            end,
            inner_encoding: Encoding::None,
            layers: hexe_core::transmuter::Chain::new(Vec::new()),
        }));
        DetectedPoint::new(span, Context::Plugin("vendor.range".into()), name).with_encoding(chain)
    };
    let (reg, _h) = registry();
    let _p = vendor(
        &reg,
        "vendor.range",
        vec![
            bad(span_of(&m, b"hello"), 3, 1, "q>reversed"),
            bad(span_of(&m, b"world"), 0, 99, "r>past-end"),
        ],
    );
    let d = reg.discover_all_points(&m, OPTS);
    assert_rule7(&m, &d);
    assert!(
        from_vendor(&d.layered, "vendor.range").is_empty(),
        "kept: {}",
        listing(&d.layered)
    );
    assert!(reg.take_faults().is_empty(), "no panic to contain");
}

fn span_bytes(m: &HttpMessage, s: Span) -> Vec<u8> {
    m.as_bytes()[s.start..s.end].to_vec()
}

/// A plugin point over the whole request hides nothing: every built-in
/// point stays and the wide point is dropped.
#[test]
fn a_plugin_point_over_the_whole_request_hides_nothing() {
    let m = msg("GET /a?q=hello HTTP/1.1\r\nHost: shop.test\r\nCookie: s=1\r\n\r\n");
    let builtin = discover(&m);
    let (reg, _h) = registry();
    let _p = vendor(
        &reg,
        "vendor.all",
        vec![DetectedPoint::new(
            Span::new(0, m.as_bytes().len()),
            Context::Plugin("vendor.all".into()),
            "all",
        )],
    );
    let d = reg.discover_all_points(&m, OPTS);
    assert_rule7(&m, &d);
    assert!(from_vendor(&d.points, "vendor.all").is_empty());
    assert_eq!(
        listing(&d.points),
        listing(&builtin.points),
        "a built-in point went missing"
    );
}

/// Two plugins naming the same bytes: one point survives (rule 7).
#[test]
fn two_plugins_on_the_same_bytes_keep_one_point() {
    let m = msg("GET /a HTTP/1.1\r\nHost: shop.test\r\n\r\n");
    let span = span_of(&m, b"1.1");
    let (reg, _h) = registry();
    let _a = vendor(
        &reg,
        "vendor.a",
        vec![DetectedPoint::new(
            span,
            Context::Plugin("vendor.v".into()),
            "a",
        )],
    );
    let _b = vendor(
        &reg,
        "vendor.b",
        vec![DetectedPoint::new(
            span,
            Context::Plugin("vendor.v".into()),
            "b",
        )],
    );
    let d = reg.discover_all_points(&m, OPTS);
    assert_rule7(&m, &d);
    assert_eq!(
        from_vendor(&d.points, "vendor.v").len(),
        1,
        "{}",
        listing(&d.points)
    );
}

/// A plugin chain nested deeper than `MAX_NESTED_DEPTH` is dropped: a
/// plugin cannot get round the depth cap hexe's own detector keeps.
#[test]
fn a_plugin_chain_past_the_depth_cap_is_dropped() {
    let m = msg("GET /a?q=hello HTTP/1.1\r\nHost: shop.test\r\n\r\n");
    let span = span_of(&m, b"hello");
    let mut enc = Encoding::None;
    for _ in 0..=MAX_NESTED_DEPTH + 1 {
        enc = Encoding::Chain(Box::new(hexe_core::insertion::ChainEncoding {
            inner: b"hello".to_vec(),
            start: 0,
            end: 5,
            inner_encoding: enc,
            layers: hexe_core::transmuter::Chain::new(Vec::new()),
        }));
    }
    let deep = DetectedPoint::new(span, Context::Plugin("vendor.deep".into()), "q>deep")
        .with_encoding(enc);
    let (reg, _h) = registry();
    let _p = vendor(&reg, "vendor.deep", vec![deep]);
    let d = reg.discover_all_points(&m, OPTS);
    assert_rule7(&m, &d);
    assert!(
        from_vendor(&d.layered, "vendor.deep").is_empty(),
        "a {}-deep plugin chain is kept",
        MAX_NESTED_DEPTH + 2
    );
}

/// A plugin that floods the merge with valid layered points is held to the
/// per-detector cap too, and the merge says it capped.
#[test]
fn a_plugin_flooding_layered_points_is_held_to_the_cap() {
    let m = msg("GET /a?q=hello HTTP/1.1\r\nHost: shop.test\r\n\r\n");
    let span = span_of(&m, b"hello");
    let flood: Vec<DetectedPoint> = (0..MAX_DETECTED_POINTS * 4)
        .map(|i| plugin_layered(span, b"hello", &format!("q>f{i}")))
        .collect();
    let (reg, _h) = registry();
    let _p = vendor(&reg, "vendor.lflood", flood);
    let d = reg.discover_all_points(&m, OPTS);
    assert_rule7(&m, &d);
    let kept = from_vendor(&d.layered, "vendor.inner").len();
    assert!(
        kept <= MAX_DETECTED_POINTS,
        "{kept} layered flood points kept (cap {MAX_DETECTED_POINTS})"
    );
    assert!(d.capped, "the merge does not say it capped");
}
