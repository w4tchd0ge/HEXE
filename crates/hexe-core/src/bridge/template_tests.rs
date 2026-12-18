//! Tests of the link and form templates (BX5): each encoding as the browser
//! writes it, the caps, and proptests over hostile fields (never a panic,
//! never a header or line a page chose, the body round-trips).

#![allow(clippy::unwrap_used)]

use super::*;
use proptest::prelude::*;
use serde_json::json;

fn text(name: &str, value: &str) -> FormField {
    FormField {
        name: name.into(),
        value: FieldValue::Text(value.into()),
    }
}

fn file(name: &str, filename: &str, ct: &str) -> FormField {
    FormField {
        name: name.into(),
        value: FieldValue::File {
            filename: filename.into(),
            content_type: ct.into(),
        },
    }
}

#[test]
fn urlencoded_is_the_browsers() {
    let f = [
        text("q", "a b&c=d"),
        text("ü", "*-._~!"),
        text("n", "1\n2\r3\r\n4"),
        file("f", "x y.txt", "text/plain"),
    ];
    assert_eq!(
        urlencoded(&f),
        "q=a+b%26c%3Dd&%C3%BC=*-._%7E%21&n=1%0D%0A2%0D%0A3%0D%0A4&f=x+y.txt"
    );
    assert_eq!(urlencoded(&[]), "");
}

#[test]
fn text_plain_is_lines() {
    assert_eq!(
        text_plain(&[text("a", "1"), text("b", "x\ny")]),
        b"a=1\r\nb=x\r\ny\r\n"
    );
}

#[test]
fn multipart_is_the_browsers_and_leaves_files_out() {
    let body = multipart(
        &[
            text("user", "ann"),
            text("na\"me\r\nX-Evil: 1", "line1\nline2"),
            file("avatar", "me\".png", "image/png"),
            file("doc", "", "evil\r\nX: y"),
        ],
        "----B",
    );
    let want = concat!(
        "------B\r\nContent-Disposition: form-data; name=\"user\"\r\n\r\nann\r\n",
        "------B\r\nContent-Disposition: form-data; name=\"na%22me%0D%0AX-Evil: 1\"\r\n\r\nline1\r\nline2\r\n",
        "------B\r\nContent-Disposition: form-data; name=\"avatar\"; filename=\"me%22.png\"\r\nContent-Type: image/png\r\n\r\n\r\n",
        "------B\r\nContent-Disposition: form-data; name=\"doc\"; filename=\"\"\r\nContent-Type: application/octet-stream\r\n\r\n\r\n",
        "------B--\r\n",
    );
    assert_eq!(String::from_utf8(body).unwrap(), want);
}

#[test]
fn a_form_body_is_read_with_its_caps() {
    let spec = FormSpec::from_json(&json!({
        "action": "https://shop.example/login?next=/",
        "method": "POST",
        "enctype": "Multipart/Form-Data",
        "fields": [
            { "name": "u", "value": "ann" },
            { "name": "f", "file": { "name": "a.txt", "type": "text/plain" } },
            { "name": "empty" },
        ],
    }))
    .unwrap();
    assert_eq!(spec.method, FormMethod::Post);
    assert_eq!(spec.enctype, Enctype::Multipart);
    assert_eq!(spec.fields.len(), 3);
    assert_eq!(spec.fields[2].value, FieldValue::Text(String::new()));
    // Defaults: GET, urlencoded; an unknown enctype is urlencoded.
    let d =
        FormSpec::from_json(&json!({ "action": "https://a.example/", "enctype": "x/y" })).unwrap();
    assert_eq!(
        (d.method, d.enctype),
        (FormMethod::Get, Enctype::UrlEncoded)
    );
    for (body, field) in [
        (json!("x"), "form"),
        (json!({}), "form.action"),
        (json!({ "action": 3 }), "form.action"),
        (
            json!({ "action": "https://a/", "method": "dialog" }),
            "form.method",
        ),
        (
            json!({ "action": "https://a/", "fields": {} }),
            "form.fields",
        ),
        (
            json!({ "action": "https://a/", "fields": [3] }),
            "form.fields",
        ),
        (
            json!({ "action": "https://a/", "fields": [{ "value": "x" }] }),
            "form.fields",
        ),
        (
            json!({ "action": "https://a/", "fields": [{ "name": "x", "file": "y" }] }),
            "form.fields",
        ),
        (
            json!({ "action": "https://a/", "fields": [{ "name": "x".repeat(MAX_NAME + 1) }] }),
            "form.fields",
        ),
        (json!({ "action": "x".repeat(MAX_URL + 1) }), "form.action"),
    ] {
        match FormSpec::from_json(&body) {
            Err(TemplateBodyError::Bad { field: f, .. }) => assert_eq!(f, field, "{body}"),
            other => panic!("{body}: {other:?}"),
        }
    }
    let many: Vec<_> = (0..=MAX_FIELDS)
        .map(|i| json!({ "name": format!("f{i}") }))
        .collect();
    assert_eq!(
        FormSpec::from_json(&json!({ "action": "https://a/", "fields": many })),
        Err(TemplateBodyError::TooLarge)
    );
    assert_eq!(
        parse_link(&json!({ "url": "https://a/" })).unwrap(),
        "https://a/"
    );
    assert!(parse_link(&json!("https://a/")).is_err());
    assert!(parse_link(&json!({})).is_err());
}

#[test]
fn get_replaces_the_query_and_post_carries_a_body() {
    let mut spec = FormSpec {
        action: "https://a.example/s?old=1#frag".into(),
        method: FormMethod::Get,
        enctype: Enctype::Multipart,
        fields: vec![text("q", "x y")],
    };
    assert_eq!(action_base(&spec.action), "https://a.example/s");
    let e = encode(&spec, "----B").unwrap();
    assert_eq!(e.query.as_deref(), Some("q=x+y"));
    assert_eq!(e.body, None);
    spec.method = FormMethod::Post;
    spec.fields.push(file("f", "a", "text/plain"));
    let e = encode(&spec, "----B").unwrap();
    let (ct, body) = e.body.unwrap();
    assert_eq!(ct, "multipart/form-data; boundary=----B");
    assert!(body.starts_with(b"------B\r\n"));
    assert_eq!(e.files_left_out, 1);
    // Too large.
    spec.fields = (0..20).map(|_| text("v", &"x".repeat(MAX_VALUE))).collect();
    assert_eq!(encode(&spec, "----B"), Err(TemplateBodyError::TooLarge));
}

#[test]
fn a_fresh_boundary_looks_like_chromiums_and_avoids_the_fields() {
    let b = new_boundary().unwrap();
    assert!(b.starts_with(BOUNDARY_PREFIX));
    assert_eq!(b.len(), BOUNDARY_PREFIX.len() + 16);
    assert!(b.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-'));
    let spec = FormSpec {
        action: "https://a/".into(),
        method: FormMethod::Post,
        enctype: Enctype::Multipart,
        fields: vec![text("a", "b")],
    };
    assert!(encode_with_fresh_boundary(&spec).unwrap().is_ok());
}

const HEAD: &[u8] =
    b"GET /login HTTP/1.1\r\nHost: shop.example\r\nCookie: s=1\r\nOrigin: https://old\r\nContent-Length: 9\r\n\r\n";

#[test]
fn with_request_rewrites_the_line_and_the_body_headers() {
    let head = HttpMessage::request(HEAD.to_vec());
    let m = with_request(
        &head,
        "POST",
        "/login",
        Some(("application/x-www-form-urlencoded", b"a=1")),
        Some("https://shop.example"),
    )
    .unwrap();
    assert_eq!(
        String::from_utf8_lossy(m.as_bytes()),
        "POST /login HTTP/1.1\r\nHost: shop.example\r\nCookie: s=1\r\nOrigin: https://shop.example\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 3\r\n\r\na=1"
    );
    // GET: no body headers, Origin kept when none is given.
    let g = with_request(&head, "GET", "/s?q=1", None, None).unwrap();
    assert_eq!(
        String::from_utf8_lossy(g.as_bytes()),
        "GET /s?q=1 HTTP/1.1\r\nHost: shop.example\r\nCookie: s=1\r\nOrigin: https://old\r\n\r\n"
    );
    // A target or origin that could break a line is refused.
    assert!(with_request(&head, "GET", "/a b", None, None).is_none());
    assert!(with_request(&head, "GET", "/a\r\nX: y", None, None).is_none());
    assert!(with_request(&head, "GET", "/", None, Some("a\r\nb")).is_none());
    assert!(with_request(
        &HttpMessage::request(b"junk".to_vec()),
        "GET",
        "/",
        None,
        None
    )
    .is_none());
}

/// Splits a multipart body back into `(header block, content)` parts.
fn parts(body: &[u8], boundary: &str) -> Vec<(String, Vec<u8>)> {
    let text = body.to_vec();
    let delim = format!("--{boundary}");
    let s = String::from_utf8_lossy(&text).into_owned();
    let end = format!("{delim}--\r\n");
    assert!(s.ends_with(&end), "closing delimiter");
    let inner = &s[..s.len() - end.len()];
    inner
        .split(&format!("{delim}\r\n"))
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (h, c) = p.split_once("\r\n\r\n").unwrap();
            let c = c.strip_suffix("\r\n").unwrap();
            (h.to_owned(), c.as_bytes().to_vec())
        })
        .collect()
}

/// The browser's decoder for `application/x-www-form-urlencoded`.
fn urldecode(s: &str) -> Vec<(String, String)> {
    if s.is_empty() {
        return Vec::new();
    }
    let dec = |t: &str| {
        let b = t.as_bytes();
        let mut out = Vec::new();
        let mut i = 0;
        while i < b.len() {
            match b[i] {
                b'+' => out.push(b' '),
                b'%' => {
                    let h = std::str::from_utf8(&b[i + 1..i + 3]).unwrap();
                    out.push(u8::from_str_radix(h, 16).unwrap());
                    i += 2;
                }
                c => out.push(c),
            }
            i += 1;
        }
        String::from_utf8(out).unwrap()
    };
    s.split('&')
        .map(|kv| {
            let (k, v) = kv.split_once('=').unwrap();
            (dec(k), dec(v))
        })
        .collect()
}

fn field_strategy() -> impl Strategy<Value = FormField> {
    (
        ".{0,24}",
        prop_oneof![
            ".{0,48}".prop_map(FieldValue::Text),
            (".{0,24}", ".{0,24}").prop_map(|(filename, content_type)| FieldValue::File {
                filename,
                content_type,
            }),
        ],
    )
        .prop_map(|(name, value)| FormField { name, value })
}

proptest! {
    /// Arbitrary JSON never panics the reader.
    #[test]
    fn reading_any_json_never_panics(s in ".{0,256}") {
        if let Ok(v) = serde_json::from_str::<Value>(&s) {
            let _ = FormSpec::from_json(&v);
            let _ = parse_link(&v);
        }
    }

    /// Hostile fields: urlencoded is plain ASCII of its alphabet and
    /// decodes back to the fields (newlines as CRLF).
    #[test]
    fn urlencoded_round_trips(fields in proptest::collection::vec(field_strategy(), 0..8)) {
        let enc = urlencoded(&fields);
        prop_assert!(enc.bytes().all(|b| b.is_ascii_alphanumeric() || b"*-._+%&=".contains(&b)));
        let want: Vec<(String, String)> = fields
            .iter()
            .map(|f| (crlf(&f.name), crlf(text_of(&f.value))))
            .collect();
        prop_assert_eq!(urldecode(&enc), want);
    }

    /// Hostile fields: multipart parts parse back one per field, each with
    /// exactly the header lines HEXE writes (a name cannot add one).
    #[test]
    fn multipart_parts_round_trip(fields in proptest::collection::vec(field_strategy(), 0..8)) {
        let spec = FormSpec {
            action: "https://a.example/".into(),
            method: FormMethod::Post,
            enctype: Enctype::Multipart,
            fields: fields.clone(),
        };
        let e = encode_with_fresh_boundary(&spec).unwrap().unwrap();
        let (ct, body) = e.body.unwrap();
        let boundary = ct.split_once("boundary=").unwrap().1.to_owned();
        let got = parts(&body, &boundary);
        prop_assert_eq!(got.len(), fields.len());
        for ((h, c), f) in got.iter().zip(&fields) {
            let lines: Vec<&str> = h.split("\r\n").collect();
            match &f.value {
                FieldValue::Text(t) => {
                    prop_assert_eq!(lines.len(), 1);
                    prop_assert_eq!(c, &crlf(t).into_bytes());
                }
                FieldValue::File { .. } => {
                    prop_assert_eq!(lines.len(), 2);
                    prop_assert!(lines[1].starts_with("Content-Type: "));
                    prop_assert!(c.is_empty());
                }
            }
            prop_assert!(lines[0].starts_with("Content-Disposition: form-data; name=\""));
            prop_assert!(!lines[0].contains('\r') && !lines[0].contains('\n'));
        }
    }

    /// A whole form request: one request line, HEXE's headers only, and a
    /// Content-Length that equals the body.
    #[test]
    fn a_form_request_has_hexes_framing(
        fields in proptest::collection::vec(field_strategy(), 0..6),
        enctype in prop_oneof![Just(Enctype::UrlEncoded), Just(Enctype::Multipart), Just(Enctype::TextPlain)],
    ) {
        let spec = FormSpec {
            action: "https://a.example/x".into(),
            method: FormMethod::Post,
            enctype,
            fields,
        };
        let e = encode_with_fresh_boundary(&spec).unwrap().unwrap();
        let (ct, body) = e.body.unwrap();
        let head = HttpMessage::request(HEAD.to_vec());
        let m = with_request(&head, "POST", "/x", Some((&ct, &body)), Some("https://a.example")).unwrap();
        let raw = m.as_bytes();
        let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head_text = String::from_utf8_lossy(&raw[..split]).into_owned();
        let names: Vec<&str> = head_text
            .split("\r\n")
            .skip(1)
            .map(|l| l.split(':').next().unwrap())
            .collect();
        prop_assert_eq!(names, ["Host", "Cookie", "Origin", "Content-Type", "Content-Length"]);
        prop_assert_eq!(&raw[split + 4..], &body[..]);
        let len = format!("Content-Length: {}", body.len());
        prop_assert!(head_text.contains(&len));
    }
}
