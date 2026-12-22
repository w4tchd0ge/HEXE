//! Tests of the `capture.state` / `credential.offer` parser (BX6).

#![allow(clippy::unwrap_used)]

use super::*;
use proptest::prelude::*;
use serde_json::json;

const SHA: &str = "ab12cd34ef56ab12cd34ef56ab12cd34ef56ab12cd34ef56ab12cd34ef56ab12";

fn obj(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap()
}

fn field(e: CaptureError) -> &'static str {
    match e {
        CaptureError::Bad { field, .. } => field,
        CaptureError::TooLarge => "too_large",
    }
}

fn full(values: bool) -> Value {
    let mut cookie =
        json!({"name": "sid", "size": 32, "sha256": SHA, "http_only": true, "secure": true});
    let mut item = json!({"key": "token", "size": 812, "sha256": SHA, "jwt": true});
    if values {
        cookie["value"] = json!("s3cr3t");
        item["value"] = json!("eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.c2ln");
    }
    json!({
        "origin": "https://shop.example",
        "page_url": "https://shop.example/cart?x=1",
        "values": values,
        "cookies": [cookie],
        "storage": {"local": [item], "session": []},
        "endpoints": [
            {"url": "https://shop.example/api/orders", "how": "fetch"},
            {"url": "https://cdn.example/x.js#frag", "how": "link"},
        ],
    })
}

#[test]
fn a_default_capture_parses_keys_and_digests_only() {
    let c = parse_capture(&obj(full(false))).unwrap();
    assert_eq!(origin_text(&c.origin), "https://shop.example");
    assert!(!c.values);
    assert_eq!(c.cookies.len(), 1);
    let k = &c.cookies[0];
    assert_eq!(
        (k.name.as_str(), k.size, k.http_only, k.secure),
        ("sid", 32, true, true)
    );
    assert_eq!(k.value, None);
    assert_eq!(c.local[0].key, "token");
    assert!(c.local[0].jwt);
    assert_eq!(c.local[0].value, None);
    assert_eq!(c.endpoints.len(), 2);
    assert_eq!(c.endpoints[0].how, How::Fetch);
    assert_eq!(c.endpoints[1].url.target, "/x.js", "no fragment");
}

#[test]
fn values_come_only_with_the_second_choice() {
    let c = parse_capture(&obj(full(true))).unwrap();
    assert_eq!(c.cookies[0].value.as_deref(), Some("s3cr3t"));
    assert!(c.local[0].value.is_some());
    // A value in a capture that did not ask for values is refused.
    let mut forged = full(false);
    forged["cookies"][0]["value"] = json!("s3cr3t");
    assert_eq!(field(parse_capture(&obj(forged)).unwrap_err()), "cookies");
    let mut forged = full(false);
    forged["storage"]["local"][0]["value"] = json!("v");
    assert_eq!(
        field(parse_capture(&obj(forged)).unwrap_err()),
        "storage.local"
    );
    // `value_omitted` means nothing without values.
    let mut b = full(false);
    b["storage"]["local"][0]["value_omitted"] = json!(true);
    assert!(!parse_capture(&obj(b)).unwrap().local[0].value_omitted);
}

#[test]
fn every_field_is_checked() {
    let cases: Vec<(Value, &str)> = vec![
        (json!({"origin": "https://shop.example/cart"}), "origin"),
        (json!({"origin": "https://shop.example?x"}), "origin"),
        (json!({"origin": "ftp://shop.example"}), "origin"),
        (json!({"origin": 7}), "origin"),
        (
            json!({"origin": "https://shop.example", "page_url": "https://shop.example/cart", "values": "yes"}),
            "values",
        ),
        (
            json!({"origin": "https://shop.example", "page_url": "https://other.example/"}),
            "page_url",
        ),
        (
            json!({"origin": "https://shop.example", "page_url": "https://shop.example/cart", "cookies": {}}),
            "cookies",
        ),
        (
            json!({"origin": "https://shop.example", "page_url": "https://shop.example/cart", "cookies": [{"name": "a=b", "size": 1, "sha256": SHA}]}),
            "cookies",
        ),
        (
            json!({"origin": "https://shop.example", "page_url": "https://shop.example/cart", "cookies": [{"name": "a", "size": -1, "sha256": SHA}]}),
            "cookies",
        ),
        (
            json!({"origin": "https://shop.example", "page_url": "https://shop.example/cart", "cookies": [{"name": "a", "size": 1, "sha256": "AB"}]}),
            "cookies",
        ),
        (
            json!({"origin": "https://shop.example", "page_url": "https://shop.example/cart", "cookies": [{"name": "a", "size": 1, "sha256": SHA, "http_only": 1}]}),
            "cookies",
        ),
        (
            json!({"origin": "https://shop.example", "page_url": "https://shop.example/cart", "storage": []}),
            "storage",
        ),
        (
            json!({"origin": "https://shop.example", "page_url": "https://shop.example/cart", "storage": {"session": [{"key": "", "size": 1, "sha256": SHA}]}}),
            "storage.session",
        ),
        (
            json!({"origin": "https://shop.example", "page_url": "https://shop.example/cart", "endpoints": [{"url": 3, "how": "link"}]}),
            "endpoints",
        ),
        (
            json!({"origin": "https://shop.example", "page_url": "https://shop.example/cart", "endpoints": [{"url": "https://a.example/", "how": "beacon"}]}),
            "endpoints",
        ),
    ];
    for (body, want) in cases {
        assert_eq!(
            field(parse_capture(&obj(body.clone())).unwrap_err()),
            want,
            "{body}"
        );
    }
}

/// An endpoint URL HEXE cannot file is skipped, the rest kept.
#[test]
fn unusable_endpoint_urls_are_skipped() {
    let c = parse_capture(&obj(
        json!({"origin": "https://shop.example", "page_url": "https://shop.example/cart", "endpoints": [
            {"url": "javascript:alert(1)", "how": "link"},
            {"url": "https://user:pw@shop.example/", "how": "link"},
            {"url": "https://shop.example/a b", "how": "link"},
            {"url": "https://shop.example/ok", "how": "form"},
        ]}),
    ))
    .unwrap();
    assert_eq!(c.endpoints.len(), 1);
    assert_eq!(c.endpoints[0].url.target, "/ok");
}

#[test]
fn caps_hold() {
    let many = |n: usize| -> Vec<Value> {
        (0..n)
            .map(|i| json!({"name": format!("c{i}"), "size": 1, "sha256": SHA}))
            .collect()
    };
    let b = json!({"origin": "http://a.example", "page_url": "http://a.example/", "cookies": many(MAX_COOKIES)});
    assert_eq!(parse_capture(&obj(b)).unwrap().cookies.len(), MAX_COOKIES);
    let b = json!({"origin": "http://a.example", "page_url": "http://a.example/", "cookies": many(MAX_COOKIES + 1)});
    assert_eq!(field(parse_capture(&obj(b)).unwrap_err()), "cookies");
    // Values: each within its cap, all within 256 KiB.
    let big = "v".repeat(MAX_COOKIE_VALUE + 1);
    let b = json!({"origin": "http://a.example", "page_url": "http://a.example/", "values": true,
        "cookies": [{"name": "a", "size": 1, "sha256": SHA, "value": big}]});
    assert_eq!(field(parse_capture(&obj(b)).unwrap_err()), "cookies");
    let v = "v".repeat(MAX_STORAGE_VALUE);
    let items: Vec<Value> = (0..20)
        .map(|i| json!({"key": format!("k{i}"), "size": 1, "sha256": SHA, "value": v}))
        .collect();
    let b = json!({"origin": "http://a.example", "page_url": "http://a.example/", "values": true, "storage": {"local": items}});
    assert_eq!(parse_capture(&obj(b)).unwrap_err(), CaptureError::TooLarge);
}

#[test]
fn a_name_counts_once() {
    let b = json!({"origin": "http://a.example", "page_url": "http://a.example/", "cookies": [
        {"name": "a", "size": 1, "sha256": SHA, "http_only": true},
        {"name": "a", "size": 2, "sha256": SHA},
    ]});
    let c = parse_capture(&obj(b)).unwrap();
    assert_eq!(c.cookies.len(), 1);
    assert!(c.cookies[0].http_only, "the first stands for the name");
}

#[test]
fn an_offer_parses_and_hides_its_value() {
    let o = parse_offer(&obj(json!({
        "origin": "https://shop.example", "page_url": "https://shop.example/cart", "from": "local", "name": "token", "value": "eyJx.eyJy.z"
    })))
    .unwrap();
    assert_eq!(o.from, OfferFrom::Local);
    assert!(
        !format!("{o:?}").contains("eyJx"),
        "Debug never shows the token"
    );
    for (body, want) in [
        (
            json!({"origin": "https://shop.example", "page_url": "https://shop.example/cart", "from": "disk", "name": "t", "value": "v"}),
            "from",
        ),
        (
            json!({"origin": "https://shop.example", "page_url": "https://shop.example/cart", "from": "cookie", "name": "", "value": "v"}),
            "name",
        ),
        (
            json!({"origin": "https://shop.example", "page_url": "https://shop.example/cart", "from": "cookie", "name": "t", "value": ""}),
            "value",
        ),
        (
            json!({"origin": "https://shop.example", "page_url": "https://shop.example/cart", "from": "cookie", "name": "t", "value": "a\nb"}),
            "value",
        ),
        (
            json!({"origin": "https://shop.example", "page_url": "https://shop.example/cart", "from": "cookie", "name": "t",
                   "value": "a".repeat(MAX_OFFER_VALUE + 1)}),
            "value",
        ),
        (
            json!({"origin": "nope", "from": "cookie", "name": "t", "value": "v"}),
            "origin",
        ),
    ] {
        assert_eq!(field(parse_offer(&obj(body)).unwrap_err()), want);
    }
}

fn any_json() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::Bool),
        any::<i64>().prop_map(|n| json!(n)),
        ".{0,40}".prop_map(Value::String),
        Just(json!(SHA)),
        Just(json!("https://shop.example")),
        Just(json!("https://shop.example/a?b#c")),
    ];
    leaf.prop_recursive(4, 64, 8, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..8).prop_map(Value::Array),
            prop::collection::btree_map(
                prop_oneof![
                    Just("origin".to_owned()),
                    Just("values".to_owned()),
                    Just("cookies".to_owned()),
                    Just("storage".to_owned()),
                    Just("local".to_owned()),
                    Just("session".to_owned()),
                    Just("endpoints".to_owned()),
                    Just("name".to_owned()),
                    Just("key".to_owned()),
                    Just("size".to_owned()),
                    Just("sha256".to_owned()),
                    Just("value".to_owned()),
                    Just("url".to_owned()),
                    Just("how".to_owned()),
                    Just("from".to_owned()),
                    "[a-z_]{1,8}",
                ],
                inner,
                0..8
            )
            .prop_map(|m| Value::Object(m.into_iter().collect())),
        ]
    })
}

proptest! {
    /// Hostile bodies never panic; what parses keeps its caps and holds a
    /// value only when it asked for values.
    #[test]
    fn hostile_bodies_never_panic(v in any_json(), values in any::<bool>()) {
        let mut body = match v {
            Value::Object(m) => m,
            other => {
                let mut m = Map::new();
                m.insert("cookies".into(), other);
                m
            }
        };
        body.entry("origin").or_insert(json!("https://shop.example"));
        body.entry("page_url").or_insert(json!("https://shop.example/"));
        if values {
            body.insert("values".into(), json!(true));
        }
        if let Ok(c) = parse_capture(&body) {
            prop_assert!(c.cookies.len() <= MAX_COOKIES);
            prop_assert!(c.local.len() <= MAX_KEYS && c.session.len() <= MAX_KEYS);
            prop_assert!(c.endpoints.len() <= MAX_ENDPOINTS);
            if !c.values {
                prop_assert!(c.cookies.iter().all(|k| k.value.is_none()));
                prop_assert!(c.local.iter().chain(&c.session).all(|k| k.value.is_none()));
            }
        }
        let _ = parse_offer(&body);
    }

    /// Any string as an origin or a cookie name: no panic.
    #[test]
    fn hostile_strings_never_panic(s in ".{0,300}") {
        let _ = parse_origin(&s);
        let _ = parse_capture(&obj(json!({"origin": s.clone()})));
        let _ = parse_capture(&obj(json!({"origin": "http://a.example", "page_url": "http://a.example/",
            "cookies": [{"name": s.clone(), "size": 1, "sha256": SHA}],
            "storage": {"local": [{"key": s.clone(), "size": 1, "sha256": SHA}]},
            "endpoints": [{"url": s, "how": "link"}]})));
    }
}

/// BX6 review: `page_url` is the document the browser read; HEXE checks
/// the scope on it, so both bodies need it and it must share the origin.
#[test]
fn the_page_url_is_required_and_on_the_origin() {
    let c = parse_capture(&obj(full(false))).unwrap();
    assert_eq!(c.page.target, "/cart?x=1");
    for page in [
        json!(null),
        json!(7),
        json!("https://evil.example/cart"),
        json!("http://shop.example/"),
        json!("/cart"),
    ] {
        let mut b = full(false);
        b["page_url"] = page.clone();
        assert_eq!(
            field(parse_capture(&obj(b)).unwrap_err()),
            "page_url",
            "{page}"
        );
    }
    let mut b = full(false);
    b.as_object_mut().unwrap().remove("page_url");
    assert_eq!(field(parse_capture(&obj(b)).unwrap_err()), "page_url");
    let offer = |page: Value| {
        let mut b = json!({"origin": "https://shop.example", "from": "local", "name": "token", "value": "eyJx.eyJy.z"});
        if !page.is_null() {
            b["page_url"] = page;
        }
        parse_offer(&obj(b))
    };
    assert_eq!(
        offer(json!("https://shop.example/app/x"))
            .unwrap()
            .page
            .target,
        "/app/x"
    );
    assert_eq!(field(offer(json!(null)).unwrap_err()), "page_url");
    assert_eq!(
        field(offer(json!("https://other.example/")).unwrap_err()),
        "page_url"
    );
}
