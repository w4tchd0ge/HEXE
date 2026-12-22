//! Tests of the Recast body and method conversions (D6).

use proptest::prelude::*;

use super::*;
use crate::recast::method::MethodChange;

/// The multipart file-upload fixture: a text field `user` and a file field
/// `avatar` (`me.png`, `image/png`, binary bytes with NUL, CRLF and a
/// `--not-the-boundary` line inside), as PHP would see them in `$_POST` and
/// `$_FILES`.
const UPLOAD: &[u8] = include_bytes!("testdata/upload.http");
/// A check on a refusal.
type ErrCheck = fn(&ConvertError) -> bool;

const UPLOAD_BOUNDARY: &[u8] = b"----hexeFixtureBoundary7MA4YWxkTrZu0gW";

fn req(raw: &str) -> HttpMessage {
    HttpMessage::request(raw.as_bytes().to_vec())
}

fn text(msg: &HttpMessage) -> String {
    String::from_utf8_lossy(msg.as_bytes()).into_owned()
}

/// Rule 2 checks on a converted message: the cached parse is the parse of
/// the bytes, every span lies inside the buffer, there is exactly one
/// `Content-Type` over a body and `Content-Length` matches it.
fn assert_consistent(msg: &HttpMessage) {
    let fresh = HttpMessage::request(msg.as_bytes().to_vec());
    assert_eq!(fresh.parsed(), msg.parsed(), "parse is not of the bytes");
    let len = msg.len();
    assert!(msg.body_span().end <= len);
    for h in msg.headers() {
        assert!(h.full_span().end <= len);
    }
    for p in msg.body_params() {
        assert!(p.span.end <= len);
    }
    if !msg.body().is_empty() {
        assert_eq!(
            msg.headers_named("content-type").count(),
            1,
            "{}",
            text(msg)
        );
    }
    if let Some(cl) = msg.header_value("content-length") {
        assert_eq!(cl, msg.body().len().to_string().as_bytes(), "{}", text(msg));
    }
}

fn convert(msg: &HttpMessage, to: BodyFormat) -> Result<(HttpMessage, Conversion), ConvertError> {
    let opts = ConvertOptions {
        boundary: Some(b"B0undary".to_vec()),
        ..ConvertOptions::default()
    };
    convert_body(msg, to, &opts)
}

fn fields_of(msg: &HttpMessage) -> Vec<Field> {
    read_fields(msg).expect("read").1
}

const FORM_POST: &str = "POST /login HTTP/1.1\r\nHost: h\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 30\r\n\r\nuser=al+ice&pass=p%26ss&x=%E2%9C%93";

// ---- form -----------------------------------------------------------------

#[test]
fn form_to_json_and_back() {
    let (json, c) = convert(&req(FORM_POST), BodyFormat::Json).expect("json");
    assert_eq!(c.from, BodyFormat::Form);
    assert_eq!(
        json.body(),
        "{\"user\":\"al ice\",\"pass\":\"p&ss\",\"x\":\"\u{2713}\"}".as_bytes()
    );
    assert_eq!(
        json.header_value("content-type"),
        Some(&b"application/json"[..])
    );
    assert_consistent(&json);
    let (form, _) = convert(&json, BodyFormat::Form).expect("form");
    assert_eq!(form.body(), b"user=al+ice&pass=p%26ss&x=%E2%9C%93");
    assert_eq!(
        text(&form),
        "POST /login HTTP/1.1\r\nHost: h\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 35\r\n\r\nuser=al+ice&pass=p%26ss&x=%E2%9C%93"
    );
    assert_consistent(&form);
}

#[test]
fn form_to_xml_and_multipart() {
    let (xml, _) = convert(&req(FORM_POST), BodyFormat::Xml).expect("xml");
    assert_eq!(
        xml.body(),
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><root><user>al ice</user><pass>p&amp;ss</pass><x>\u{2713}</x></root>".as_bytes()
    );
    assert_consistent(&xml);
    let (mp, _) = convert(&xml, BodyFormat::Multipart).expect("multipart");
    assert_eq!(
        mp.header_value("content-type"),
        Some(&b"multipart/form-data; boundary=B0undary"[..])
    );
    assert_eq!(
        mp.body(),
        "--B0undary\r\nContent-Disposition: form-data; name=\"user\"\r\n\r\nal ice\r\n--B0undary\r\nContent-Disposition: form-data; name=\"pass\"\r\n\r\np&ss\r\n--B0undary\r\nContent-Disposition: form-data; name=\"x\"\r\n\r\n\u{2713}\r\n--B0undary--\r\n".as_bytes()
    );
    assert_consistent(&mp);
    // The parsed view sees the new parts.
    assert_eq!(mp.body_params().len(), 3);
    let (back, _) = convert(&mp, BodyFormat::Form).expect("form");
    assert_eq!(back.body(), b"user=al+ice&pass=p%26ss&x=%E2%9C%93");
}

#[test]
fn form_notes_bare_keys_and_empty_segments() {
    let msg =
        req("POST / HTTP/1.1\r\nContent-Type: application/x-www-form-urlencoded\r\n\r\n&a&&b=%zz&");
    let (json, c) = convert(&msg, BodyFormat::Json).expect("json");
    assert_eq!(json.body(), b"{\"a\":\"\",\"b\":\"%zz\"}");
    assert!(c.notes.contains(&ConvertNote::BareKey));
    assert!(c.notes.contains(&ConvertNote::EmptySegments));
}

#[test]
fn form_bytes_that_are_not_utf8_refuse_json_and_xml_but_go_to_multipart() {
    let msg = req(
        "POST / HTTP/1.1\r\nContent-Type: application/x-www-form-urlencoded\r\n\r\nbin=%FF%00%FE",
    );
    assert!(matches!(
        convert(&msg, BodyFormat::Json),
        Err(ConvertError::NotUtf8(_))
    ));
    assert!(matches!(
        convert(&msg, BodyFormat::Xml),
        Err(ConvertError::NotUtf8(_))
    ));
    let (mp, _) = convert(&msg, BodyFormat::Multipart).expect("multipart");
    assert!(mp.body().windows(3).any(|w| w == b"\xff\x00\xfe"));
    let (back, _) = convert(&mp, BodyFormat::Form).expect("form");
    assert_eq!(back.body(), b"bin=%FF%00%FE");
}

#[test]
fn duplicate_names_group_into_a_json_array() {
    let msg = req(
        "POST / HTTP/1.1\r\nContent-Type: application/x-www-form-urlencoded\r\n\r\na=1&b=2&a=3",
    );
    let (json, c) = convert(&msg, BodyFormat::Json).expect("json");
    assert_eq!(json.body(), b"{\"a\":[\"1\",\"3\"],\"b\":\"2\"}");
    assert_eq!(c.notes, vec![ConvertNote::DuplicatesGrouped]);
    let (form, _) = convert(&json, BodyFormat::Form).expect("form");
    assert_eq!(form.body(), b"a=1&a=3&b=2");
    // XML keeps repeated elements in place.
    let (xml, _) = convert(&msg, BodyFormat::Xml).expect("xml");
    assert!(xml
        .body()
        .ends_with(b"<root><a>1</a><b>2</b><a>3</a></root>"));
}

// ---- JSON -----------------------------------------------------------------

#[test]
fn json_scalars_flatten_and_keep_their_literal_text() {
    let msg = req("PUT /api HTTP/1.1\r\nContent-Type: application/json; charset=utf-8\r\n\r\n {\"n\": -1.50e+3, \"t\":true,\"f\" :false,\"z\":null,\"s\":\"a\\\"b\\\\c\\u00e9\\ud83d\\ude00\\n\",\"arr\":[1,\"x\"]}\n");
    let (form, c) = convert(&msg, BodyFormat::Form).expect("form");
    assert_eq!(
        form.body(),
        b"n=-1.50e%2B3&t=true&f=false&z=&s=a%22b%5Cc%C3%A9%F0%9F%98%80%0A&arr=1&arr=x"
    );
    assert_eq!(c.notes, vec![ConvertNote::TypesFlattened]);
    assert_consistent(&form);
}

#[test]
fn json_keeps_duplicate_keys_as_fields() {
    let msg =
        req("POST / HTTP/1.1\r\nContent-Type: application/json\r\n\r\n{\"a\":\"1\",\"a\":\"2\"}");
    let (form, _) = convert(&msg, BodyFormat::Form).expect("form");
    assert_eq!(form.body(), b"a=1&a=2");
}

#[test]
fn json_refusals() {
    let cases: &[(&str, ErrCheck)] = &[
        (
            "{\"a\":{\"b\":1}}",
            |e| matches!(e, ConvertError::Nested(n) if n == "a"),
        ),
        ("{\"a\":[[1]]}", |e| matches!(e, ConvertError::Nested(_))),
        ("{\"a\":[{}]}", |e| matches!(e, ConvertError::Nested(_))),
        ("{\"a\":[]}", |e| matches!(e, ConvertError::EmptyArray(_))),
        ("[1,2]", |e| matches!(e, ConvertError::Malformed { .. })),
        ("\"s\"", |e| matches!(e, ConvertError::Malformed { .. })),
        ("{\"a\":1}x", |e| {
            matches!(e, ConvertError::Malformed { .. })
        }),
        ("{\"a\":1,}", |e| {
            matches!(e, ConvertError::Malformed { .. })
        }),
        ("{\"a\":01}", |e| {
            matches!(e, ConvertError::Malformed { .. })
        }),
        ("{\"a\":\"\\ud800\"}", |e| {
            matches!(e, ConvertError::Malformed { .. })
        }),
        ("{\"a\":\"\\udc00\"}", |e| {
            matches!(e, ConvertError::Malformed { .. })
        }),
        ("{\"a\":\"\\x\"}", |e| {
            matches!(e, ConvertError::Malformed { .. })
        }),
        ("{\"a\":\"tab\there\"}", |e| {
            matches!(e, ConvertError::Malformed { .. })
        }),
        ("{\"a\":tru}", |e| {
            matches!(e, ConvertError::Malformed { .. })
        }),
        ("{\"a\":\"open", |e| {
            matches!(e, ConvertError::Malformed { .. })
        }),
        ("{", |e| matches!(e, ConvertError::Malformed { .. })),
    ];
    for (body, ok) in cases {
        let msg = req(&format!(
            "POST / HTTP/1.1\r\nContent-Type: application/json\r\n\r\n{body}"
        ));
        let err = convert(&msg, BodyFormat::Form).expect_err(body);
        assert!(ok(&err), "{body}: {err:?}");
    }
    let mut raw = b"POST / HTTP/1.1\r\nContent-Type: application/json\r\n\r\n{\"a\":\"".to_vec();
    raw.extend_from_slice(b"\xff\"}");
    let err = convert(&HttpMessage::request(raw), BodyFormat::Form).expect_err("not utf-8");
    assert!(matches!(err, ConvertError::NotUtf8(_)));
}

#[test]
fn json_escapes_controls_quotes_and_keeps_unicode() {
    let fields = vec![Field::text("k\"\\", "\u{1}\u{8}\t\n\r\u{c}\u{7f}é😀")];
    let mut notes = Notes::default();
    let out = json::write(&fields, &mut notes).expect("write");
    assert_eq!(
        out,
        "{\"k\\\"\\\\\":\"\\u0001\\b\\t\\n\\r\\f\u{7f}é😀\"}".as_bytes()
    );
    let back = json::parse(&out, &mut notes).expect("parse");
    assert_eq!(back, fields);
}

#[test]
fn an_empty_json_object_becomes_an_empty_form() {
    let msg =
        req("POST / HTTP/1.1\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{}");
    let (form, _) = convert(&msg, BodyFormat::Form).expect("form");
    assert_eq!(
        text(&form),
        "POST / HTTP/1.1\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 0\r\n\r\n"
    );
    let (xml, _) = convert(&msg, BodyFormat::Xml).expect("xml");
    assert!(xml.body().ends_with(b"<root/>"));
    let (mp, _) = convert(&msg, BodyFormat::Multipart).expect("mp");
    assert_eq!(mp.body(), b"--B0undary--\r\n");
}

// ---- XML ------------------------------------------------------------------

#[test]
fn xml_reads_references_cdata_and_normalises_line_ends() {
    let msg = req("POST / HTTP/1.1\r\nContent-Type: text/xml\r\n\r\n<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n<req>\r\n  <a>x &amp; y &lt;&#233;&#x1F600;</a>\r\n  <b/>\r\n  <c><![CDATA[<raw> & ]]>tail</c>\r\n  <d>l1\r\nl2\rl3&#13;</d>\r\n</req>\r\n");
    let fields = fields_of(&msg);
    assert_eq!(
        fields,
        vec![
            Field::text("a", "x & y <é😀"),
            Field::text("b", ""),
            Field::text("c", "<raw> & tail"),
            Field::text("d", "l1\nl2\nl3\r"),
        ]
    );
    let (json, _) = convert(&msg, BodyFormat::Json).expect("json");
    assert_eq!(
        json.body(),
        "{\"a\":\"x & y <é😀\",\"b\":\"\",\"c\":\"<raw> & tail\",\"d\":\"l1\\nl2\\nl3\\r\"}"
            .as_bytes()
    );
    // And back: the CR survives as a reference.
    let (xml, _) = convert(&json, BodyFormat::Xml).expect("xml");
    assert!(xml.body().ends_with(b"<d>l1\nl2\nl3&#13;</d></root>"));
    assert_eq!(fields_of(&xml), fields);
}

#[test]
fn xml_refuses_structure_it_cannot_flatten() {
    let cases: &[(&str, &str)] = &[
        (
            "<!DOCTYPE r [<!ENTITY x SYSTEM \"file:///etc/passwd\">]><r><a>&x;</a></r>",
            "doctype",
        ),
        ("<r><a>&x;</a></r>", "reference"),
        ("<r a=\"1\"><b>1</b></r>", "root attr"),
        ("<r><b c=\"1\">1</b></r>", "child attr"),
        ("<r><b c=\"1\"/></r>", "empty attr"),
        ("<r>text<b>1</b></r>", "mixed"),
        ("<r><b><c>1</c></b></r>", "nested"),
        ("<r><!-- c --><b>1</b></r>", "comment"),
        ("<r><?pi x?><b>1</b></r>", "pi"),
        ("<r><b>1</b></r><r/>", "two roots"),
        ("<r><b>1</c></r>", "mismatch"),
        ("<r><b>1</b>", "unclosed"),
        (
            "<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><r/>",
            "charset",
        ),
        ("junk<r/>", "leading text"),
    ];
    for (body, what) in cases {
        let msg = req(&format!(
            "POST / HTTP/1.1\r\nContent-Type: application/xml\r\n\r\n{body}"
        ));
        let r = convert(&msg, BodyFormat::Form);
        assert!(r.is_err(), "{what}: {r:?}");
    }
}

#[test]
fn xml_write_refuses_bad_names_and_text() {
    for name in ["1a", "a b", "a:b", "xmlthing", "XMLa", "", "a<"] {
        let err = xml::write(&[Field::text(name, "v")], b"root").expect_err(name);
        assert!(matches!(err, ConvertError::NotAnXmlName(_)), "{name}");
    }
    let err = xml::write(&[Field::text("a", "\u{1}")], b"root").expect_err("ctl");
    assert!(matches!(err, ConvertError::NotXmlText(_)));
    let err = xml::write(&[Field::text("a", "\u{FFFE}")], b"root").expect_err("fffe");
    assert!(matches!(err, ConvertError::NotXmlText(_)));
    let err = xml::write(&[Field::text("a", "v")], b"1root").expect_err("root");
    assert!(matches!(err, ConvertError::NotAnXmlName(_)));
    // Unicode letters are names.
    let out = xml::write(&[Field::text("größe", "ü")], "données".as_bytes()).expect("unicode");
    assert!(out.ends_with("<données><größe>ü</größe></données>".as_bytes()));
}

#[test]
fn the_xml_root_comes_from_the_options() {
    let opts = ConvertOptions {
        xml_root: b"user".to_vec(),
        ..ConvertOptions::default()
    };
    let (xml, _) = convert_body(&req(FORM_POST), BodyFormat::Xml, &opts).expect("xml");
    assert!(xml
        .body()
        .starts_with(b"<?xml version=\"1.0\" encoding=\"UTF-8\"?><user><user>"));
}

// ---- multipart ------------------------------------------------------------

#[test]
fn the_upload_fixture_reads_as_a_text_field_and_a_binary_file() {
    let msg = HttpMessage::request(UPLOAD.to_vec());
    let (from, fields, notes) = read_fields(&msg).expect("read");
    assert_eq!(from, BodyFormat::Multipart);
    assert!(notes.is_empty());
    assert_eq!(fields.len(), 2);
    assert_eq!(fields[0], Field::text("user", "al\u{ef}ce"));
    let avatar = &fields[1];
    assert_eq!(avatar.name, b"avatar");
    let meta = avatar.file.as_ref().expect("file");
    assert_eq!(meta.filename, b"me.png");
    assert_eq!(meta.content_type.as_deref(), Some(&b"image/png"[..]));
    assert!(avatar.value.starts_with(b"\x89PNG\r\n\x1a\n\x00"));
    assert!(avatar
        .value
        .ends_with(b"\r\n--not-the-boundary\r\n\xff\xfe"));
    // Writing the same fields with the same boundary rebuilds the body
    // byte for byte.
    let (body, boundary) = build_multipart(&fields, Some(UPLOAD_BOUNDARY)).expect("build");
    assert_eq!(boundary, UPLOAD_BOUNDARY);
    assert_eq!(body.as_slice(), msg.body());
}

#[test]
fn a_file_part_has_no_place_outside_multipart() {
    let msg = HttpMessage::request(UPLOAD.to_vec());
    for to in [BodyFormat::Form, BodyFormat::Json, BodyFormat::Xml] {
        let err = convert(&msg, to).expect_err("file");
        assert!(
            matches!(&err, ConvertError::FilePart(n) if n == "avatar"),
            "{to:?}: {err:?}"
        );
    }
    // Multipart to multipart changes nothing.
    let (same, c) = convert(&msg, BodyFormat::Multipart).expect("same");
    assert_eq!(c.from, c.to);
    assert_eq!(same.as_bytes(), UPLOAD);
}

#[test]
fn building_a_file_upload() {
    let fields = vec![
        Field::text("MAX_FILE_SIZE", "30000"),
        Field::file(
            "userfile",
            "shell.php",
            Some(b"application/x-php".to_vec()),
            b"<?php echo 1; ?>\n".to_vec(),
        ),
        Field::file("blob", "a.bin", None, vec![0, 255, 13, 10]),
    ];
    let (body, _) = build_multipart(&fields, Some(b"xyz")).expect("build");
    assert_eq!(
        body,
        b"--xyz\r\nContent-Disposition: form-data; name=\"MAX_FILE_SIZE\"\r\n\r\n30000\r\n--xyz\r\nContent-Disposition: form-data; name=\"userfile\"; filename=\"shell.php\"\r\nContent-Type: application/x-php\r\n\r\n<?php echo 1; ?>\n\r\n--xyz\r\nContent-Disposition: form-data; name=\"blob\"; filename=\"a.bin\"\r\nContent-Type: application/octet-stream\r\n\r\n\x00\xff\r\n\r\n--xyz--\r\n"
    );
    // The engine's own parser reads it back.
    let mut raw =
        b"POST /upload.php HTTP/1.1\r\nContent-Type: multipart/form-data; boundary=xyz\r\n\r\n"
            .to_vec();
    raw.extend_from_slice(&body);
    // A file written without a type reads back with the default one.
    let mut expected = fields;
    if let Some(meta) = expected.get_mut(2).and_then(|f| f.file.as_mut()) {
        meta.content_type = Some(b"application/octet-stream".to_vec());
    }
    assert_eq!(fields_of(&HttpMessage::request(raw)), expected);
}

#[test]
fn boundaries_never_collide_with_content() {
    let fields = vec![Field::text("a", "--xyz\r\n"), Field::text("b", "1")];
    assert!(matches!(
        build_multipart(&fields, Some(b"xyz")),
        Err(ConvertError::BoundaryCollides)
    ));
    let too_long = [b'a'; MAX_BOUNDARY_LEN + 1];
    let bad: [&[u8]; 5] = [b"", b"a b", b"a\"b", b"a;b", &too_long];
    for bad in bad {
        assert!(
            matches!(
                build_multipart(&fields, Some(bad)),
                Err(ConvertError::BadBoundary)
            ),
            "{bad:?}"
        );
    }
    let drawn = new_boundary().expect("random");
    assert!(valid_boundary(&drawn));
    assert_ne!(drawn, new_boundary().expect("random"));
    let (body, boundary) = build_multipart(&fields, None).expect("build");
    let count = body
        .windows(boundary.len())
        .filter(|w| *w == boundary.as_slice())
        .count();
    assert_eq!(count, 3, "only the delimiters hold the boundary");
}

#[test]
fn multipart_names_that_cannot_be_quoted_are_refused() {
    for name in ["a\"b", "a\\b", "a\r\nb", "a\0"] {
        let err = build_multipart(&[Field::text(name, "v")], Some(b"x")).expect_err(name);
        assert!(matches!(err, ConvertError::NotAPartName(_)), "{name:?}");
    }
    let err = build_multipart(
        &[Field::file("f", "a\".php", None, b"x".to_vec())],
        Some(b"x"),
    )
    .expect_err("filename");
    assert!(matches!(err, ConvertError::NotAPartName(_)));
    let err = build_multipart(
        &[Field::file(
            "f",
            "a",
            Some(b"text/x\r\nX: 1".to_vec()),
            b"x".to_vec(),
        )],
        Some(b"x"),
    )
    .expect_err("type");
    assert!(matches!(err, ConvertError::BadPartContentType(_)));
    // A form value with a quote converts to JSON but not to multipart names.
    let msg =
        req("POST / HTTP/1.1\r\nContent-Type: application/x-www-form-urlencoded\r\n\r\na%22b=1");
    assert!(matches!(
        convert(&msg, BodyFormat::Multipart),
        Err(ConvertError::NotAPartName(_))
    ));
}

#[test]
fn multipart_refusals() {
    let ct = "Content-Type: multipart/form-data; boundary=b\r\n\r\n";
    let cases: &[(&str, &str)] = &[
        ("--b\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\n1\r\n", "unclosed"),
        ("--b\r\nContent-Disposition: form-data\r\n\r\n1\r\n--b--\r\n", "unnamed"),
        ("--b\r\nContent-Disposition: form-data; name=\"a\"\r\nX-Extra: 1\r\n\r\n1\r\n--b--\r\n", "extra header"),
        ("--b\r\nContent-Disposition: form-data; name=\"a\"; filename*=UTF-8''x\r\n\r\n1\r\n--b--\r\n", "filename*"),
        ("--b\r\nContent-Disposition: attachment; name=\"a\"\r\n\r\n1\r\n--b--\r\n", "not form-data"),
        ("--b\r\nContent-Disposition: form-data; name=\"a\"\r\nContent-Type: text/plain\r\n\r\n1\r\n--b--\r\n", "typed text"),
        ("--b\r\nContent-Disposition: form-data; name=\"a\"; name=\"c\"\r\n\r\n1\r\n--b--\r\n", "two names"),
        ("--b\r\nContent-Disposition: form-data; name=\"a\r\n\r\n1\r\n--b--\r\n", "open quote"),
        ("--b\r\nContent-Disposition: form-data; name=\"a\"\r\n--b--\r\n", "no blank line"),
        ("no delimiter at all", "no delimiter"),
    ];
    for (body, what) in cases {
        let msg = req(&format!("POST / HTTP/1.1\r\n{ct}{body}"));
        let r = convert(&msg, BodyFormat::Form);
        assert!(r.is_err(), "{what}: {r:?}");
    }
    // No boundary in the header: the body is not split at all.
    let msg = req("POST / HTTP/1.1\r\nContent-Type: multipart/form-data\r\n\r\n--b\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\n1\r\n--b--\r\n");
    let err = convert(&msg, BodyFormat::Form).expect_err("no boundary");
    assert!(
        matches!(
            err,
            ConvertError::Malformed {
                reason: "no boundary or no delimiter",
                ..
            }
        ),
        "{err:?}"
    );
}

#[test]
fn an_empty_filename_is_still_a_file() {
    let msg = req("POST / HTTP/1.1\r\nContent-Type: multipart/form-data; boundary=b\r\n\r\n--b\r\nContent-Disposition: form-data; name=\"f\"; filename=\"\"\r\nContent-Type: application/octet-stream\r\n\r\n\r\n--b--\r\n");
    let fields = fields_of(&msg);
    assert_eq!(
        fields,
        vec![Field::file(
            "f",
            "",
            Some(b"application/octet-stream".to_vec()),
            Vec::new()
        )]
    );
}

// ---- headers --------------------------------------------------------------

#[test]
fn duplicate_content_types_collapse_to_one() {
    let msg = req("POST / HTTP/1.1\r\ncontent-type: application/json\r\nX: 1\r\nContent-Type: application/json\r\n\r\n{\"a\":\"1\"}");
    let (form, _) = convert(&msg, BodyFormat::Form).expect("form");
    assert_eq!(
        text(&form),
        "POST / HTTP/1.1\r\ncontent-type: application/x-www-form-urlencoded\r\nX: 1\r\nContent-Length: 3\r\n\r\na=1"
    );
    let msg = req(
        "POST / HTTP/1.1\r\nContent-Type: application/json\r\nContent-Type: text/xml\r\n\r\n{}",
    );
    assert!(matches!(
        convert(&msg, BodyFormat::Form),
        Err(ConvertError::AmbiguousContentType)
    ));
}

#[test]
fn an_untyped_body_is_sniffed_and_gets_its_type() {
    let msg = req("POST / HTTP/1.1\nHost: h\n\n{\"a\": \"b\"}");
    let (form, c) = convert(&msg, BodyFormat::Form).expect("form");
    assert_eq!(c.from, BodyFormat::Json);
    assert_eq!(
        text(&form),
        "POST / HTTP/1.1\nHost: h\nContent-Type: application/x-www-form-urlencoded\nContent-Length: 3\n\na=b"
    );
    let msg = req("POST / HTTP/1.1\r\n\r\nplain words");
    assert!(matches!(
        convert(&msg, BodyFormat::Json),
        Err(ConvertError::UnsupportedSource(_))
    ));
}

#[test]
fn auto_length_off_leaves_content_length_as_written() {
    let opts = ConvertOptions {
        fix_length: false,
        ..ConvertOptions::default()
    };
    let (json, _) = convert_body(&req(FORM_POST), BodyFormat::Json, &opts).expect("json");
    assert_eq!(json.header_value("content-length"), Some(&b"30"[..]));
}

#[test]
fn bodies_that_are_not_content_are_refused() {
    let cases: &[(&str, ErrCheck)] = &[
        ("POST / HTTP/1.1\r\nContent-Type: application/json\r\n\r\n", |e| matches!(e, ConvertError::EmptyBody)),
        ("POST / HTTP/1.1\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n{}\r\n0\r\n\r\n", |e| matches!(e, ConvertError::Framed)),
        ("POST / HTTP/1.1\r\nContent-Type: application/json\r\nContent-Encoding: gzip\r\n\r\n\x1f", |e| matches!(e, ConvertError::Encoded(c) if c == "gzip")),
        ("POST / HTTP/1.1\r\nContent-Type: application/json; charset=iso-8859-1\r\n\r\n{}", |e| matches!(e, ConvertError::Charset(_))),
        ("POST / HTTP/1.1\r\nContent-Type: image/png\r\n\r\n\u{1}PNG", |e| matches!(e, ConvertError::UnsupportedSource(m) if m == "image/png")),
        ("POST / HTTP/1.1\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n--b--", |e| matches!(e, ConvertError::UnsupportedSource(_))),
    ];
    for (raw, ok) in cases {
        let err = convert(&req(raw), BodyFormat::Form).expect_err(raw);
        assert!(ok(&err), "{raw:?}: {err:?}");
    }
}

#[test]
fn vendor_types_read_as_their_suffix() {
    let msg = req("POST / HTTP/1.1\r\nContent-Type: application/vnd.api+json\r\n\r\n{\"a\":\"1\"}");
    assert_eq!(
        convert(&msg, BodyFormat::Form).expect("json").1.from,
        BodyFormat::Json
    );
    let msg = req("POST / HTTP/1.1\r\nContent-Type: application/soap+xml\r\n\r\n<e><a>1</a></e>");
    assert_eq!(
        convert(&msg, BodyFormat::Form).expect("xml").1.from,
        BodyFormat::Xml
    );
}

#[test]
fn repeated_round_trips_are_stable() {
    let mut msg = req(FORM_POST);
    for _ in 0..3 {
        for to in [
            BodyFormat::Json,
            BodyFormat::Xml,
            BodyFormat::Multipart,
            BodyFormat::Form,
        ] {
            msg = convert(&msg, to).expect("convert").0;
            assert_consistent(&msg);
        }
    }
    assert_eq!(
        text(&msg),
        "POST /login HTTP/1.1\r\nHost: h\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 35\r\n\r\nuser=al+ice&pass=p%26ss&x=%E2%9C%93"
    );
}

// ---- method ---------------------------------------------------------------

fn method(raw: &str, m: &str, to: BodyFormat) -> (String, MethodChange) {
    let (out, c, _) = change_method_to(&req(raw), m.as_bytes(), to, true).expect("method");
    assert_consistent(&out);
    (text(&out), c)
}

#[test]
fn get_to_post_in_each_format() {
    let get = "GET /s?q=a+b&n=%C3%A9#top HTTP/1.1\r\nHost: h\r\n\r\n";
    let (form, c) = method(get, "POST", BodyFormat::Form);
    assert_eq!(c, MethodChange::QueryToBody);
    assert_eq!(
        form,
        "POST /s#top HTTP/1.1\r\nHost: h\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 14\r\n\r\nq=a+b&n=%C3%A9"
    );
    let (json, _) = method(get, "PUT", BodyFormat::Json);
    assert!(
        json.starts_with("PUT /s#top HTTP/1.1\r\nHost: h\r\nContent-Type: application/json\r\n"),
        "{json}"
    );
    assert!(
        json.ends_with("\r\n\r\n{\"q\":\"a b\",\"n\":\"é\"}"),
        "{json}"
    );
    let (xml, _) = method(get, "PATCH", BodyFormat::Xml);
    assert!(xml.ends_with("<root><q>a b</q><n>é</n></root>"), "{xml}");
    let (mp, _) = method(get, "POST", BodyFormat::Multipart);
    assert!(
        mp.contains("Content-Type: multipart/form-data; boundary=----HexeFormBoundary"),
        "{mp}"
    );
}

#[test]
fn post_to_get_from_each_format() {
    let cases = [
        (
            "application/json",
            "{\"q\":\"a b\",\"n\":[1,2]}",
            "GET /s?x=1&q=a+b&n=1&n=2 HTTP/1.1",
        ),
        (
            "application/xml",
            "<r><q>a b</q></r>",
            "GET /s?x=1&q=a+b HTTP/1.1",
        ),
        (
            "application/x-www-form-urlencoded",
            "q=a%20b&n=1",
            "GET /s?x=1&q=a%20b&n=1 HTTP/1.1",
        ),
        (
            "application/x-www-form-urlencoded",
            "q=a b",
            "GET /s?x=1&q=a+b HTTP/1.1",
        ),
        (
            "multipart/form-data; boundary=z",
            "--z\r\nContent-Disposition: form-data; name=\"q\"\r\n\r\na b\r\n--z--\r\n",
            "GET /s?x=1&q=a+b HTTP/1.1",
        ),
    ];
    for (ct, body, line) in cases {
        let raw = format!("POST /s?x=1 HTTP/1.1\r\nHost: h\r\nContent-Type: {ct}\r\nContent-Length: {}\r\n\r\n{body}", body.len());
        let (out, c) = method(&raw, "GET", BodyFormat::Form);
        assert_eq!(c, MethodChange::BodyToQuery, "{ct}");
        assert_eq!(out, format!("{line}\r\nHost: h\r\n\r\n"), "{ct}");
    }
}

#[test]
fn method_refusals_leave_nothing_half_done() {
    let upload = String::from_utf8_lossy(UPLOAD).into_owned();
    let err = change_method_to(
        &HttpMessage::request(UPLOAD.to_vec()),
        b"GET",
        BodyFormat::Form,
        true,
    )
    .expect_err("file");
    assert!(matches!(err, ConvertError::FilePart(_)), "{upload:.40}");
    let err = change_method_to(
        &req("POST /a#f HTTP/1.1\r\nContent-Type: application/json\r\n\r\n{\"a\":\"1\"}"),
        b"GET",
        BodyFormat::Form,
        true,
    )
    .expect_err("fragment");
    assert!(matches!(err, ConvertError::Fragment));
    let err = change_method_to(
        &req("POST /a HTTP/1.1\r\nContent-Type: application/json\r\n\r\n{\"a\":{}}"),
        b"DELETE",
        BodyFormat::Form,
        true,
    )
    .expect_err("nested");
    assert!(matches!(err, ConvertError::Nested(_)));
    let err = change_method_to(
        &req("GET /a?1x=1 HTTP/1.1\r\n\r\n"),
        b"POST",
        BodyFormat::Xml,
        true,
    )
    .expect_err("xml name");
    assert!(matches!(err, ConvertError::NotAnXmlName(_)));
    let err = change_method_to(
        &req("GET / HTTP/1.1\r\n\r\n"),
        b"PO ST",
        BodyFormat::Form,
        true,
    )
    .expect_err("token");
    assert!(matches!(err, ConvertError::Method(MethodError::NotAToken)));
}

#[test]
fn bodyless_and_token_only_cases() {
    // An empty body loses every Content-Type and its length.
    let (out, c) = method(
        "POST /a HTTP/1.1\r\nContent-Type: application/json\r\nContent-Length: 0\r\nContent-Type: text/plain\r\n\r\n",
        "GET",
        BodyFormat::Form,
    );
    assert_eq!(c, MethodChange::TokenOnly);
    assert_eq!(out, "GET /a HTTP/1.1\r\n\r\n");
    // A GET with no query gains no body and no Content-Type.
    let (out, c) = method("GET /a HTTP/1.1\r\n\r\n", "POST", BodyFormat::Json);
    assert_eq!(c, MethodChange::TokenOnly);
    assert_eq!(out, "POST /a HTTP/1.1\r\n\r\n");
    // A body already there stays, with the query.
    let raw =
        "GET /a?x=1 HTTP/1.1\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{}";
    let (out, c) = method(raw, "POST", BodyFormat::Form);
    assert_eq!(c, MethodChange::TokenOnly);
    assert_eq!(out, raw.replacen("GET", "POST", 1));
    // Same class, unknown methods and framed requests swap the token only.
    for (raw, m) in [
        (
            "POST /a?x=1 HTTP/1.1\r\nContent-Type: application/json\r\n\r\n{}",
            "PUT",
        ),
        (
            "POST /a HTTP/1.1\r\nContent-Type: application/json\r\n\r\n{}",
            "PROPFIND",
        ),
        (
            "POST /a HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
            "GET",
        ),
    ] {
        let out = change_method_to(&req(raw), m.as_bytes(), BodyFormat::Form, true).expect("m");
        let out = (out.0, out.1);
        assert_eq!(out.1, MethodChange::TokenOnly, "{raw}");
        assert_eq!(text(&out.0), raw.replacen("POST", m, 1));
    }
}

#[test]
fn get_post_get_round_trips() {
    let mut raw = "GET /s?q=a+b&n=%C3%A9&e= HTTP/1.1\r\nHost: h\r\n\r\n".to_string();
    for format in [
        BodyFormat::Json,
        BodyFormat::Xml,
        BodyFormat::Multipart,
        BodyFormat::Form,
    ] {
        let (post, _) = method(&raw, "POST", format);
        let (get, c) = method(&post, "GET", format);
        assert_eq!(c, MethodChange::BodyToQuery, "{format:?}");
        assert_eq!(
            get, "GET /s?q=a+b&n=%C3%A9&e= HTTP/1.1\r\nHost: h\r\n\r\n",
            "{format:?}"
        );
        raw = get;
    }
}

// ---- properties -----------------------------------------------------------

fn name() -> impl Strategy<Value = String> {
    "[a-z_][a-z0-9_.-]{0,8}".prop_filter("reserved", |n| !n.starts_with("xml"))
}

/// Text every format carries: no control characters but tab, LF and CR,
/// no U+FFFE/U+FFFF.
fn xml_text() -> impl Strategy<Value = String> {
    proptest::collection::vec(any::<char>(), 0..12).prop_map(|cs| {
        cs.into_iter()
            .filter(|c| {
                !(u32::from(*c) < 0x20 && !matches!(c, '\t' | '\n' | '\r'))
                    && !matches!(c, '\u{FFFE}' | '\u{FFFF}')
            })
            .collect()
    })
}

fn unique_fields() -> impl Strategy<Value = Vec<Field>> {
    proptest::collection::btree_map(name(), xml_text(), 0..6)
        .prop_map(|m| m.into_iter().map(|(k, v)| Field::text(k, v)).collect())
}

proptest! {
    #[test]
    fn form_coding_round_trips(bytes in proptest::collection::vec(any::<u8>(), 0..64)) {
        let enc = form_encode(&bytes);
        prop_assert!(enc.iter().all(|b| b.is_ascii_graphic()));
        prop_assert_eq!(form_decode(&enc), bytes);
    }

    #[test]
    fn readers_never_panic(body in proptest::collection::vec(any::<u8>(), 0..256)) {
        let mut notes = Notes::default();
        let _ = json::parse(&body, &mut notes);
        let _ = xml::parse(&body);
        let _ = form::parse(&body, &mut notes);
        for ct in [
            "application/json",
            "application/xml",
            "application/x-www-form-urlencoded",
            "multipart/form-data; boundary=b",
        ] {
            let mut raw = format!("POST /a?x=1 HTTP/1.1\r\nContent-Type: {ct}\r\n\r\n").into_bytes();
            raw.extend_from_slice(&body);
            let msg = HttpMessage::request(raw);
            for to in BodyFormat::ALL {
                if let Ok((out, _)) = convert(&msg, to) {
                    assert_consistent(&out);
                }
            }
            if let Ok((out, _, _)) = change_method_to(&msg, b"GET", BodyFormat::Form, true) {
                let fresh = HttpMessage::request(out.as_bytes().to_vec());
                prop_assert_eq!(fresh.parsed(), out.parsed());
            }
        }
    }

    #[test]
    fn json_like_bodies_never_panic(body in "[{}\\[\\]\",:a-c0-9.eE+\\-\\\\u ntrufls]{0,40}") {
        let mut notes = Notes::default();
        let _ = json::parse(body.as_bytes(), &mut notes);
    }

    #[test]
    fn xml_like_bodies_never_panic(body in "[<>/a-c!?\\[\\]&;#x0-9 =\"-]{0,40}") {
        let _ = xml::parse(body.as_bytes());
    }

    #[test]
    fn fields_survive_every_format(fields in unique_fields()) {
        let mut notes = Notes::default();
        let opts = ConvertOptions::default();
        for format in BodyFormat::ALL {
            let (body, ct) = write(&fields, format, &opts, &mut notes).expect("write");
            let mut raw = b"POST / HTTP/1.1\r\nContent-Type: ".to_vec();
            raw.extend_from_slice(&ct);
            raw.extend_from_slice(b"\r\n\r\n");
            raw.extend_from_slice(&body);
            let msg = HttpMessage::request(raw);
            let back = if body.is_empty() { Vec::new() } else { fields_of(&msg) };
            prop_assert_eq!(&back, &fields, "{:?}", format);
        }
    }

    #[test]
    fn duplicates_survive_json_grouped(values in proptest::collection::vec(("[ab]", xml_text()), 1..8)) {
        let fields: Vec<Field> = values.iter().map(|(k, v)| Field::text(k.as_str(), v.as_str())).collect();
        let mut notes = Notes::default();
        let out = json::write(&fields, &mut notes).expect("write");
        let back = json::parse(&out, &mut notes).expect("parse");
        let by_name = |fs: &[Field], n: &[u8]| fs.iter().filter(|f| f.name == n).map(|f| f.value.clone()).collect::<Vec<_>>();
        let names: [&[u8]; 2] = [b"a", b"b"];
        for n in names {
            prop_assert_eq!(by_name(&back, n), by_name(&fields, n));
        }
    }

    #[test]
    fn binary_values_survive_multipart(values in proptest::collection::vec(proptest::collection::vec(any::<u8>(), 0..48), 1..4)) {
        let fields: Vec<Field> = values
            .iter()
            .enumerate()
            .map(|(i, v)| Field::file(format!("f{i}"), format!("{i}.bin"), None, v.clone()))
            .collect();
        let (body, boundary) = build_multipart(&fields, None).expect("build");
        let mut raw = b"POST / HTTP/1.1\r\nContent-Type: multipart/form-data; boundary=".to_vec();
        raw.extend_from_slice(&boundary);
        raw.extend_from_slice(b"\r\n\r\n");
        raw.extend_from_slice(&body);
        let back = fields_of(&HttpMessage::request(raw));
        let values_back: Vec<Vec<u8>> = back.into_iter().map(|f| f.value).collect();
        prop_assert_eq!(values_back, values);
    }

    #[test]
    fn query_round_trips_through_every_format(fields in unique_fields()) {
        let mut notes = Notes::default();
        let query = form::write(&fields).expect("form");
        let raw = format!("GET /p?{} HTTP/1.1\r\nHost: h\r\n\r\n", String::from_utf8_lossy(&query));
        for format in BodyFormat::ALL {
            let (post, _, _) = change_method_to(&req(&raw), b"POST", format, true).expect("post");
            assert_consistent(&post);
            let (get, _, _) = change_method_to(&post, b"GET", format, true).expect("get");
            let q = get.request_line().and_then(|l| l.query).map(|s| get.span_bytes(s).to_vec()).unwrap_or_default();
            prop_assert_eq!(form::parse(&q, &mut notes), fields.clone(), "{:?}", format);
        }
    }
}

// ---- add_file_part ---------------------------------------------------------

fn png() -> Field {
    Field::file(
        "avatar2",
        "../x.png.php",
        Some(b"image/png".to_vec()),
        b"\x89PNG\r\n\x00".to_vec(),
    )
}

#[test]
fn a_file_part_is_appended_to_a_multipart_body_byte_exactly() {
    let msg = HttpMessage::request(UPLOAD.to_vec());
    let (out, added) = add_file_part(&msg, png(), &ConvertOptions::default()).expect("add");
    assert_eq!(added.before, Some(BodyFormat::Multipart));
    assert_consistent(&out);
    // Everything before the close delimiter is untouched, the part sits
    // before it, the close delimiter and the header's boundary stay.
    let old = msg.body();
    let close = format!("--{}--\r\n", String::from_utf8_lossy(UPLOAD_BOUNDARY));
    let keep = old.len() - close.len();
    assert_eq!(&out.body()[..keep], &old[..keep]);
    assert!(out.body().ends_with(close.as_bytes()));
    assert_eq!(
        out.header_value("content-type"),
        msg.header_value("content-type")
    );
    let fields = fields_of(&out);
    assert_eq!(fields.len(), 3);
    assert_eq!(fields[2], png());
}

#[test]
fn a_file_part_converts_other_bodies_first() {
    let (out, added) =
        add_file_part(&req(FORM_POST), png(), &ConvertOptions::default()).expect("add");
    assert_eq!(added.before, Some(BodyFormat::Form));
    assert_consistent(&out);
    let fields = fields_of(&out);
    assert_eq!(fields.len(), 4);
    assert_eq!(fields[0], Field::text("user", "al ice"));
    assert_eq!(fields[3], png());
    // An empty body becomes a multipart body of the one part.
    let msg = req("POST /up HTTP/1.1\r\nHost: h\r\nContent-Type: application/json\r\n\r\n");
    let (out, added) = add_file_part(&msg, png(), &ConvertOptions::default()).expect("empty");
    assert_eq!(added.before, None);
    assert_consistent(&out);
    assert_eq!(fields_of(&out), vec![png()]);
}

#[test]
fn a_file_part_refusals_change_nothing() {
    let msg = HttpMessage::request(UPLOAD.to_vec());
    let bad = Field::file("f", "a\"b", None, b"x".to_vec());
    assert!(matches!(
        add_file_part(&msg, bad, &ConvertOptions::default()),
        Err(ConvertError::NotAPartName(_))
    ));
    let mut clash = png();
    clash.value.extend_from_slice(UPLOAD_BOUNDARY);
    assert!(matches!(
        add_file_part(&msg, clash, &ConvertOptions::default()),
        Err(ConvertError::BoundaryCollides)
    ));
    let nested = req("POST / HTTP/1.1\r\nContent-Type: application/json\r\n\r\n{\"a\":{}}");
    assert!(matches!(
        add_file_part(&nested, png(), &ConvertOptions::default()),
        Err(ConvertError::Nested(_))
    ));
    let open = req("POST / HTTP/1.1\r\nContent-Type: multipart/form-data; boundary=b\r\n\r\n--b\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\n1\r\n");
    assert!(matches!(
        add_file_part(&open, png(), &ConvertOptions::default()),
        Err(ConvertError::Malformed { .. })
    ));
}

#[test]
fn appending_keeps_preamble_epilogue_and_bare_lf_parts() {
    let raw = "POST / HTTP/1.1\r\nContent-Type: multipart/form-data; boundary=b\r\nContent-Type: multipart/form-data; boundary=b\r\n\r\npreamble\n--b\nContent-Disposition: form-data; name=\"a\"\n\n1\n--b--\nepilogue";
    let msg = req(raw);
    let (out, _) = add_file_part(&msg, png(), &ConvertOptions::default()).expect("add");
    assert_consistent(&out);
    let body = out.body();
    assert!(body
        .starts_with(b"preamble\n--b\nContent-Disposition: form-data; name=\"a\"\n\n1\n--b\r\n"));
    assert!(body.ends_with(b"\r\n--b--\nepilogue"));
    assert_eq!(fields_of(&out), vec![Field::text("a", "1"), png()]);
}

#[test]
fn an_empty_encoded_body_gets_no_file_part() {
    let msg = req("POST / HTTP/1.1\r\nContent-Encoding: gzip\r\n\r\n");
    let err = add_file_part(&msg, png(), &ConvertOptions::default()).expect_err("gzip");
    assert!(matches!(err, ConvertError::Encoded(_)));
}

#[test]
fn body_to_query_joins_cleanly() {
    let json = "Content-Type: application/json\r\n\r\n{\"q\":\"1\"}";
    let (out, _) = method(
        &format!("POST /x? HTTP/1.1\r\n{json}"),
        "GET",
        BodyFormat::Form,
    );
    assert_eq!(out, "GET /x?q=1 HTTP/1.1\r\n\r\n");
    let (out, _) = method(
        &format!("POST /x?a=1& HTTP/1.1\r\n{json}"),
        "GET",
        BodyFormat::Form,
    );
    assert_eq!(out, "GET /x?a=1&q=1 HTTP/1.1\r\n\r\n");
    // Plain text, untyped text and OPTIONS * keep their body.
    for raw in [
        "POST /x HTTP/1.1\r\nContent-Type: text/plain\r\n\r\nhello",
        "POST /x HTTP/1.1\r\n\r\nhello there",
        "POST * HTTP/1.1\r\nContent-Type: application/json\r\n\r\n{\"q\":\"1\"}",
    ] {
        let m = if raw.contains(" * ") {
            "OPTIONS"
        } else {
            "GET"
        };
        let (out, c, _) =
            change_method_to(&req(raw), m.as_bytes(), BodyFormat::Form, true).expect("kept");
        assert_eq!(c, MethodChange::BodyKept, "{raw}");
        assert_eq!(text(&out), raw.replacen("POST", m, 1));
    }
    // The notes of the move come back.
    let raw = "POST /x HTTP/1.1\r\nContent-Type: application/json\r\n\r\n{\"n\":1}";
    let (_, _, notes) = change_method_to(&req(raw), b"GET", BodyFormat::Form, true).expect("notes");
    assert_eq!(notes, vec![ConvertNote::TypesFlattened]);
}

#[test]
fn query_to_body_with_auto_length_off_writes_no_length() {
    let (out, c, _) = change_method_to(
        &req("GET /s?a=1 HTTP/1.1\r\n\r\n"),
        b"POST",
        BodyFormat::Json,
        false,
    )
    .expect("post");
    assert_eq!(c, MethodChange::QueryToBody);
    assert_eq!(
        text(&out),
        "POST /s HTTP/1.1\r\nContent-Type: application/json\r\n\r\n{\"a\":\"1\"}"
    );
}

#[test]
fn xml_names_follow_the_xml_grammar() {
    for ok in ["a", "_x", "größe", "a-b.c", "a\u{B7}b", "日本"] {
        assert!(xml::element_name_ok(ok), "{ok}");
    }
    for bad in ["\u{AA}a", "\u{BA}", "-a", ".a", "a\u{D7}", "a:b", "a/b"] {
        assert!(!xml::element_name_ok(bad), "{bad}");
    }
}

proptest! {
    #[test]
    fn appending_never_panics(body in proptest::collection::vec(any::<u8>(), 0..200)) {
        let mut raw = b"POST / HTTP/1.1\r\nContent-Type: multipart/form-data; boundary=b\r\n\r\n".to_vec();
        raw.extend_from_slice(&body);
        let msg = HttpMessage::request(raw);
        if let Ok((out, _)) = add_file_part(&msg, png(), &ConvertOptions::default()) {
            assert_consistent(&out);
            // Other parts may be ones the strict reader refuses.
            if let Ok((_, fields, _)) = read_fields(&out) {
                prop_assert_eq!(fields.last(), Some(&png()));
            }
        }
    }
}
