//! Tests of the browser-observation store (BX6).

#![allow(clippy::unwrap_used)]

use super::*;
use crate::bridge::capture::{
    parse_capture, MAX_COOKIES, MAX_KEYS, MAX_STORAGE_VALUE, MAX_VALUES_TOTAL,
};
use crate::scope::ScopeRule;
use serde_json::{json, Value};

const SHA: &str = "ab12cd34ef56ab12cd34ef56ab12cd34ef56ab12cd34ef56ab12cd34ef56ab12";

fn scope(hosts: &[&str]) -> Scope {
    hosts
        .iter()
        .fold(Scope::new(), |s, h| s.include(ScopeRule::host(h).unwrap()))
}

fn capture(body: Value) -> Capture {
    parse_capture(body.as_object().unwrap()).unwrap()
}

fn shop(values: bool) -> Capture {
    let mut cookie = json!({"name": "sid", "size": 6, "sha256": SHA, "http_only": true});
    let mut item = json!({"key": "token", "size": 9, "sha256": SHA, "jwt": true});
    if values {
        cookie["value"] = json!("s3cr3t");
        item["value"] = json!("eyJ.x.y");
    }
    capture(json!({
        "origin": "https://shop.example", "page_url": "https://shop.example/cart",
        "values": values,
        "cookies": [cookie],
        "storage": {"local": [item], "session": [{"key": "cart", "size": 2, "sha256": SHA}]},
        "endpoints": [
            {"url": "https://shop.example/api/orders?page=2", "how": "fetch"},
            {"url": "https://shop.example/api/orders", "how": "xhr"},
            {"url": "https://api.shop.example/v1/me", "how": "fetch"},
            {"url": "https://cdn.other.example/lib.js", "how": "link"},
            {"url": "https://tracker.example/p", "how": "fetch"},
        ],
    }))
}

#[test]
fn only_in_scope_origins_and_endpoints_are_kept() {
    let s = ObservationStore::in_memory();
    // An empty scope holds nothing here.
    assert_eq!(
        s.record(&shop(false), &Scope::new(), 1),
        Err(RecordError::OutOfScope)
    );
    assert_eq!(
        s.record(&shop(false), &scope(&["other.example"]), 1),
        Err(RecordError::OutOfScope)
    );
    assert!(s.snapshot().is_empty(), "nothing stored out of scope");
    // An exclude rule takes the origin out.
    let ex = scope(&["*.example"]).exclude(ScopeRule::host("shop.example").unwrap());
    assert_eq!(s.record(&shop(false), &ex, 1), Err(RecordError::OutOfScope));

    let rec = s
        .record(
            &shop(false),
            &scope(&["shop.example", "api.shop.example"]),
            5,
        )
        .unwrap();
    assert_eq!(
        rec,
        Recorded {
            cookies: 1,
            storage_keys: 2,
            endpoints: 3,
            dropped_out_of_scope: 2,
            values: false,
        }
    );
    let rows = s.snapshot();
    let origins: Vec<&str> = rows.iter().map(|o| o.origin.as_str()).collect();
    assert_eq!(
        origins,
        ["https://api.shop.example", "https://shop.example"]
    );
    let shop = &rows[1];
    assert_eq!(
        shop.endpoints.len(),
        1,
        "one path, query dropped, deduplicated"
    );
    assert_eq!(shop.endpoints[0].path, "/api/orders");
    assert_eq!(shop.endpoints[0].how, How::Fetch);
    assert!(
        rows[0].cookies.is_empty(),
        "an endpoint-only origin has no cookies"
    );
    assert!(rows
        .iter()
        .all(|o| !o.origin.contains("tracker") && !o.origin.contains("cdn")));
}

#[test]
fn digests_by_default_values_on_the_second_choice() {
    let s = ObservationStore::in_memory();
    let sc = scope(&["shop.example"]);
    s.record(&shop(false), &sc, 1).unwrap();
    let o = &s.snapshot()[0];
    assert!(!o.values);
    assert_eq!(o.cookies[0].value, None);
    assert_eq!(o.cookies[0].sha256, SHA);
    assert_eq!(o.local[0].value, None);
    assert!(o.local[0].jwt);

    s.record(&shop(true), &sc, 2).unwrap();
    let o = &s.snapshot()[0];
    assert!(o.values);
    assert_eq!(o.cookies[0].value.as_deref(), Some("s3cr3t"));
    // A later digest capture replaces the values: the latest capture wins.
    s.record(&shop(false), &sc, 3).unwrap();
    let o = &s.snapshot()[0];
    assert!(!o.values);
    assert_eq!(o.cookies[0].value, None);
    assert_eq!(o.captured_ms, 3);
}

#[test]
fn the_oldest_origin_goes_past_the_cap() {
    let s = ObservationStore::in_memory();
    let sc = scope(&["*.example"]);
    for i in 0..=MAX_ORIGINS {
        let c = capture(
            json!({"origin": format!("https://h{i}.example"), "page_url": format!("https://h{i}.example/")}),
        );
        s.record(&c, &sc, i64::try_from(i).unwrap()).unwrap();
    }
    let rows = s.snapshot();
    assert_eq!(rows.len(), MAX_ORIGINS);
    assert!(!rows.iter().any(|o| o.origin == "https://h0.example"));
}

#[test]
fn endpoints_per_origin_are_capped() {
    let s = ObservationStore::in_memory();
    let sc = scope(&["shop.example"]);
    for batch in 0..3 {
        let eps: Vec<Value> = (0..300)
            .map(|i| json!({"url": format!("https://shop.example/p{batch}/{i}"), "how": "link"}))
            .collect();
        s.record(
            &capture(json!({"origin": "https://shop.example", "page_url": "https://shop.example/", "endpoints": eps})),
            &sc,
            batch,
        )
        .unwrap();
    }
    assert_eq!(s.snapshot()[0].endpoints.len(), MAX_ENDPOINTS_PER_ORIGIN);
}

#[tokio::test]
async fn it_survives_a_reopen_and_notifies() {
    let dir = tempfile::tempdir().unwrap();
    let (s, err) = ObservationStore::open(dir.path());
    assert!(err.is_none());
    let woke = s.changed();
    s.record(&shop(true), &scope(&["shop.example"]), 7).unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), woke.notified())
        .await
        .expect("a record wakes the listener");
    s.save().await.unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.path().join(FILE))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600, "values may be in it: owner-only");
    }
    let before = s.snapshot();
    drop(s);
    let (again, err) = ObservationStore::open(dir.path());
    assert!(err.is_none());
    assert_eq!(again.snapshot(), before);
}

#[test]
fn a_bad_file_is_set_aside_not_deleted() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(FILE), b"{not json").unwrap();
    let (s, err) = ObservationStore::open(dir.path());
    assert!(matches!(err, Some(StoreError::Corrupt { .. })), "{err:?}");
    assert!(s.snapshot().is_empty());
    assert!(dir.path().join(format!("{FILE}.bad")).exists());
}

#[test]
fn a_hand_edited_origin_is_skipped() {
    let dir = tempfile::tempdir().unwrap();
    let body = json!({"version": 1, "origins": [
        {"origin": "javascript:alert(1)", "captured_ms": 1},
        {"origin": "https://shop.example", "captured_ms": 1},
    ]});
    std::fs::write(dir.path().join(FILE), body.to_string()).unwrap();
    let (s, err) = ObservationStore::open(dir.path());
    assert!(err.is_none());
    let rows = s.snapshot();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].origin, "https://shop.example");
}

fn at(page: &str) -> Capture {
    capture(json!({
        "origin": "https://shop.example", "page_url": page,
        "cookies": [{"name": "sid", "size": 6, "sha256": SHA}],
        "endpoints": [
            {"url": "https://shop.example/app/api", "how": "fetch"},
            {"url": "https://shop.example/admin/users", "how": "link"},
        ],
    }))
}

/// BX6 review: the scope is checked on the page the browser read, so a
/// path include takes a page under it and a path exclude refuses one.
#[test]
fn path_rules_hold_on_the_page() {
    let app = Scope::new().include(
        ScopeRule::host("shop.example")
            .unwrap()
            .with_path("/app/")
            .unwrap(),
    );
    let s = ObservationStore::in_memory();
    let rec = s
        .record(&at("https://shop.example/app/cart"), &app, 1)
        .unwrap();
    assert_eq!(
        (rec.cookies, rec.endpoints, rec.dropped_out_of_scope),
        (1, 1, 1)
    );
    assert_eq!(s.snapshot()[0].page.as_deref(), Some("/app/cart"));
    assert_eq!(
        s.record(&at("https://shop.example/blog"), &app, 2),
        Err(RecordError::OutOfScope),
        "outside the path include"
    );
    let ex = scope(&["shop.example"]).exclude(
        ScopeRule::host("shop.example")
            .unwrap()
            .with_path("/admin/")
            .unwrap(),
    );
    let s = ObservationStore::in_memory();
    assert_eq!(
        s.record(&at("https://shop.example/admin/panel"), &ex, 1),
        Err(RecordError::OutOfScope),
        "a path exclude refuses the page"
    );
    assert!(s.snapshot().is_empty());
    let rec = s.record(&at("https://shop.example/"), &ex, 1).unwrap();
    assert_eq!((rec.endpoints, rec.dropped_out_of_scope), (1, 1));
}

/// BX6 review: the Map reads only what is in the scope as it is now.
#[test]
fn the_map_reads_only_what_is_in_scope_now() {
    let s = ObservationStore::in_memory();
    let wide = scope(&["shop.example"]);
    s.record(&at("https://shop.example/app/cart"), &wide, 1)
        .unwrap();
    assert_eq!(s.in_scope(&wide).len(), 1);
    assert_eq!(s.in_scope(&wide)[0].endpoints.len(), 2);
    // Narrowed to /app/: the page and one endpoint stay.
    let app = Scope::new().include(
        ScopeRule::host("shop.example")
            .unwrap()
            .with_path("/app/")
            .unwrap(),
    );
    let rows = s.in_scope(&app);
    assert_eq!(rows[0].cookies.len(), 1);
    let paths: Vec<&str> = rows[0].endpoints.iter().map(|e| e.path.as_str()).collect();
    assert_eq!(paths, ["/app/api"]);
    let eps = s.endpoints_in_scope(&app);
    assert_eq!(eps.len(), 1);
    assert_eq!(eps[0].1.len(), 1);
    // Narrowed to /admin/: the page's cookies are not shown, its endpoint is.
    let admin = Scope::new().include(
        ScopeRule::host("shop.example")
            .unwrap()
            .with_path("/admin/")
            .unwrap(),
    );
    let rows = s.in_scope(&admin);
    assert!(rows[0].cookies.is_empty());
    assert_eq!(rows[0].endpoints.len(), 1);
    // Out of scope now: nothing.
    assert!(s.in_scope(&scope(&["other.example"])).is_empty());
    assert!(s.in_scope(&Scope::new()).is_empty());
    assert!(s.endpoints_in_scope(&Scope::new()).is_empty());
}

/// BX6 review: a hand-edited or corrupt file is held to what a capture
/// could record: caps, the values rule, MAX_ORIGINS.
#[test]
fn a_tampered_file_is_held_to_the_caps_on_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let cookie = |name: String, value: Option<&str>| {
        let mut c = json!({"name": name, "size": 1, "sha256": SHA});
        if let Some(v) = value {
            c["value"] = json!(v);
        }
        c
    };
    let mut cookies: Vec<Value> = (0..100).map(|i| cookie(format!("c{i}"), None)).collect();
    cookies.insert(0, cookie("bad;name".into(), None));
    cookies.insert(1, json!({"name": "nosha", "size": 1, "sha256": "zz"}));
    let mut rows = vec![
        // Values without `values: true`: dropped.
        json!({"origin": "https://shop.example", "captured_ms": 100, "values": false,
               "page": "/cart",
               "cookies": [cookie("sid".into(), Some("s3cr3t"))],
               "local": [{"key": "token", "size": 3, "sha256": SHA, "value": "abc", "value_omitted": true}],
               "endpoints": [{"path": "/a", "how": "link"}, {"path": "/a", "how": "link"},
                             {"path": "no-slash", "how": "link"}, {"path": "/q?x=1", "how": "link"}]}),
        // Over the caps, values allowed but too long.
        json!({"origin": "https://big.example/", "captured_ms": 100, "values": true,
               "page": "javascript:x",
               "cookies": cookies,
               "local": (0..200).map(|i| json!({"key": format!("k{i}"), "size": 1, "sha256": SHA,
                                                 "value": "v".repeat(MAX_STORAGE_VALUE + usize::from(i == 0))}))
                                .collect::<Vec<_>>(),
               "endpoints": (0..600).map(|i| json!({"path": format!("/p{i}"), "how": "link"})).collect::<Vec<_>>()}),
    ];
    // Past MAX_ORIGINS: the oldest go.
    for i in 0..MAX_ORIGINS {
        rows.push(json!({"origin": format!("https://h{i}.example"), "captured_ms": i}));
    }
    let body = json!({"version": 1, "origins": rows});
    std::fs::write(dir.path().join(FILE), body.to_string()).unwrap();
    let (s, err) = ObservationStore::open(dir.path());
    assert!(err.is_none());
    let rows = s.snapshot();
    assert_eq!(rows.len(), MAX_ORIGINS);
    assert!(!rows
        .iter()
        .any(|o| o.origin == "https://h0.example" || o.origin == "https://h1.example"));
    let shop = rows
        .iter()
        .find(|o| o.origin == "https://shop.example")
        .unwrap();
    assert_eq!(shop.cookies[0].value, None, "no value without values: true");
    assert_eq!(shop.local[0].value, None);
    assert!(!shop.local[0].value_omitted);
    let paths: Vec<&str> = shop.endpoints.iter().map(|e| e.path.as_str()).collect();
    assert_eq!(paths, ["/a"]);
    assert_eq!(shop.page.as_deref(), Some("/cart"));
    let big = rows
        .iter()
        .find(|o| o.origin == "https://big.example")
        .unwrap();
    assert_eq!(big.page, None, "a page off the origin is dropped");
    assert_eq!(big.cookies.len(), MAX_COOKIES);
    assert_eq!(big.cookies[0].name, "c0", "bad names and digests dropped");
    assert_eq!(big.local.len(), MAX_KEYS);
    assert_eq!(big.local[0].value, None, "over the per-value cap");
    let kept: usize = big
        .local
        .iter()
        .filter_map(|i| i.value.as_ref())
        .map(String::len)
        .sum();
    assert!(kept <= MAX_VALUES_TOTAL, "{kept}");
    assert_eq!(big.endpoints.len(), MAX_ENDPOINTS_PER_ORIGIN);
}
