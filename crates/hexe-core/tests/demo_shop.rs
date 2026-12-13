//! The demo shop end to end (Q7, tutorial brief §12): the session's
//! statuses in order, each planted flaw as the tutorial script expects it,
//! the real `reflected-input` check firing at `/search?q=`, determinism,
//! and the loopback-only client reaching it.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::Duration;

use tokio_util::sync::CancellationToken;

use hexe_core::demo::shop::EXPORT_TRACE;
use hexe_core::demo::{
    play_session, session_script, DemoShop, ShopConfig, FIXED_DATE, FOREIGN_ACCOUNT_MARKERS,
};
use hexe_core::http::HttpMessage;
use hexe_core::insertion::{discover_with, DiscoverOptions};
use hexe_core::net::{Client, ClientConfig, ConnectPolicy, SendOptions};
use hexe_core::scanner::{CheckRegistry, InsertionTarget, ScanRunner, Verdict};
use hexe_core::send::SendEngine;

fn shop() -> DemoShop {
    DemoShop::start(ShopConfig {
        preferred_port: 0,
        ..ShopConfig::default()
    })
    .unwrap()
}

fn loopback_client() -> Client {
    Client::new(ClientConfig {
        connect: ConnectPolicy::LoopbackOnly,
        read_timeout: Duration::from_secs(5),
        ..ClientConfig::default()
    })
    .unwrap()
}

fn body(msg: &HttpMessage) -> String {
    String::from_utf8_lossy(msg.body()).into_owned()
}

async fn get(client: &Client, shop: &DemoShop, path: &str) -> HttpMessage {
    let raw = format!("GET {path} HTTP/1.1\r\nHost: {}\r\n\r\n", shop.local_addr());
    client
        .send(
            &shop.target(),
            &HttpMessage::request(raw.into_bytes()),
            &SendOptions::default(),
        )
        .await
        .unwrap()
        .response
}

#[tokio::test]
async fn the_session_answers_the_storyboard_statuses_in_order() {
    let shop = shop();
    let exchanges = play_session(&loopback_client(), shop.local_addr())
        .await
        .unwrap();
    let got: Vec<u16> = exchanges
        .iter()
        .map(|e| e.response.status_code().unwrap())
        .collect();
    let want: Vec<u16> = session_script().iter().map(|s| s.expect).collect();
    assert_eq!(got, want);
    assert_eq!(
        want,
        [
            200, 200, 200, 302, 200, 200, 200, 403, 404, 200, 201, 500, 401, 200, 200, 200, 404,
            200, 200, 200
        ]
    );
    // #11 is the cart lead's normal answer; #12 the trace.
    assert_eq!(
        body(&exchanges[10].response),
        "{\"ok\": true, \"items\": 3}"
    );
    assert!(body(&exchanges[11].response).contains("ValueError: unsupported range"));
    for e in &exchanges {
        assert_eq!(e.response.header_value("date"), Some(FIXED_DATE.as_bytes()));
        assert_eq!(e.response.header_value("server"), Some(&b"shopd/2.4"[..]));
    }
}

#[tokio::test]
async fn two_runs_are_byte_identical() {
    let a = shop();
    let b = shop();
    let one = play_session(&loopback_client(), a.local_addr())
        .await
        .unwrap();
    let two = play_session(&loopback_client(), b.local_addr())
        .await
        .unwrap();
    for (x, y) in one.iter().zip(&two) {
        // Only the port differs between two shops; it is never in a response
        // except where a page links to its own origin (none does).
        assert_eq!(x.response.as_bytes(), y.response.as_bytes());
    }
    // A reset shop replays identically too (session ids restart).
    a.reset();
    let three = play_session(&loopback_client(), a.local_addr())
        .await
        .unwrap();
    for (x, y) in one.iter().zip(&three) {
        assert_eq!(x.response.as_bytes(), y.response.as_bytes());
    }
}

#[tokio::test]
async fn flaw_1_export_is_a_500_with_the_trace() {
    let shop = shop();
    let r = get(
        &loopback_client(),
        &shop,
        "/api/v1/export?fmt=csv&from=2026-01-01",
    )
    .await;
    assert_eq!(r.status_code(), Some(500));
    assert_eq!(body(&r), EXPORT_TRACE);
    assert!(body(&r).starts_with("Traceback (most recent call last):"));
}

#[tokio::test]
async fn flaw_2_negative_qty_is_accepted_and_zero_is_not() {
    let shop = shop();
    let client = loopback_client();
    let cast = |qty: &'static str| {
        let body = format!(r#"{{"sku":"A-1001","qty":{qty},"coupon":"WELCOME10"}}"#);
        let raw = format!(
            "POST /api/v1/cart HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            shop.local_addr(),
            body.len()
        );
        let client = client.clone();
        let target = shop.target();
        async move {
            client
                .send(
                    &target,
                    &HttpMessage::request(raw.into_bytes()),
                    &SendOptions::default(),
                )
                .await
                .unwrap()
                .response
        }
    };
    let r = cast("-3").await;
    assert_eq!(r.status_code(), Some(201));
    assert_eq!(body(&r), "{\"ok\": true, \"items\": -3}");
    assert_eq!(cast("0").await.status_code(), Some(400));
    assert_eq!(cast("\"three\"").await.status_code(), Some(400));
}

#[tokio::test]
async fn flaw_4_a_foreign_account_is_readable() {
    let shop = shop();
    let client = loopback_client();
    let r = get(&client, &shop, "/api/v1/users/43").await;
    assert_eq!(r.status_code(), Some(200));
    let text = body(&r);
    assert!(FOREIGN_ACCOUNT_MARKERS.iter().any(|m| text.contains(m)));
    assert_eq!(
        get(&client, &shop, "/api/v1/users/1").await.status_code(),
        Some(403)
    );
    assert_eq!(
        get(&client, &shop, "/api/v1/users/9001")
            .await
            .status_code(),
        Some(404)
    );
}

/// Flaw 3 as the Scan chapter finds it: the real built-in `reflected-input`
/// check, at the point discovery names `param.value q`, through `ScanRunner`.
#[tokio::test]
async fn flaw_3_the_reflected_input_check_fires_at_search_q() {
    let shop = shop();
    let raw = format!(
        "GET /search?q=hexe&sort=name&page=1 HTTP/1.1\r\nHost: {}\r\n\r\n",
        shop.local_addr()
    );
    let msg = HttpMessage::request(raw.into_bytes());
    let point = discover_with(
        &msg,
        DiscoverOptions {
            headers: true,
            host: true,
            structural: false,
        },
    )
    .points
    .into_iter()
    .find(|p| p.name == "q")
    .expect("a point for q");
    assert_eq!(point.context.taxonomy(), "param.value");
    let registry = CheckRegistry::builtin().unwrap();
    assert!(registry
        .checks_for_point(&point)
        .iter()
        .any(|c| c.id() == "reflected-input"));
    let check = registry.get("reflected-input").cloned().unwrap();
    let runner = ScanRunner::new(SendEngine::new(loopback_client()));
    let it = InsertionTarget::at_point(shop.target(), msg, point);
    let report = runner
        .run(&check, &it, "demo", &CancellationToken::new())
        .await
        .expect("the scan runs");
    let Verdict::Matched(issue) = &report.verdict else {
        panic!("reflected-input did not fire: {:?}", report.verdict);
    };
    assert_eq!(issue.check_id, "reflected-input");
}

#[tokio::test]
async fn the_loopback_only_client_reaches_the_shop_and_nothing_else() {
    let shop = shop();
    let client = loopback_client();
    assert_eq!(get(&client, &shop, "/").await.status_code(), Some(200));
    let raw = HttpMessage::request(b"GET / HTTP/1.1\r\nHost: example.com\r\n\r\n".to_vec());
    let target = hexe_core::net::Target::new(hexe_core::net::Scheme::Http, "example.com", 80);
    let err = client
        .send(&target, &raw, &SendOptions::default())
        .await
        .unwrap_err();
    assert!(matches!(err, hexe_core::net::NetError::Refused(_)), "{err}");
}
