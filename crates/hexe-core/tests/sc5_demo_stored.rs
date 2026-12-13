//! SC5 tutorial practice task "Run stored-reflection" (QA-2646): the demo
//! shop stores the last search term and `/recent` shows it again, so the
//! built-in `stored-reflection` check, planting at `/search?q=` and reading
//! `read_url = /recent`, fires.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::Duration;

use tokio_util::sync::CancellationToken;

use hexe_core::demo::{DemoShop, ShopConfig};
use hexe_core::http::HttpMessage;
use hexe_core::insertion::{discover_with, DiscoverOptions};
use hexe_core::net::{Client, ClientConfig, ConnectPolicy, SendOptions};
use hexe_core::scanner::{CheckParams, CheckRegistry, InsertionTarget, ScanRunner, Verdict};
use hexe_core::send::SendEngine;

fn shop() -> DemoShop {
    DemoShop::start(ShopConfig {
        preferred_port: 0,
        ..ShopConfig::default()
    })
    .unwrap()
}

fn client() -> Client {
    Client::new(ClientConfig {
        connect: ConnectPolicy::LoopbackOnly,
        read_timeout: Duration::from_secs(5),
        ..ClientConfig::default()
    })
    .unwrap()
}

async fn get(client: &Client, shop: &DemoShop, path: &str) -> String {
    let raw = format!("GET {path} HTTP/1.1\r\nHost: {}\r\n\r\n", shop.local_addr());
    let r = client
        .send(
            &shop.target(),
            &HttpMessage::request(raw.into_bytes()),
            &SendOptions::default(),
        )
        .await
        .unwrap()
        .response;
    String::from_utf8_lossy(r.body()).into_owned()
}

#[tokio::test]
async fn recent_shows_the_last_search_escaped() {
    let shop = shop();
    let c = client();
    assert!(get(&c, &shop, "/recent").await.contains("No searches yet"));
    let _ = get(&c, &shop, "/search?q=%3Cb%3Ehexe").await;
    let page = get(&c, &shop, "/recent").await;
    assert!(page.contains("&lt;b&gt;hexe"), "{page}");
    assert!(!page.contains("<b>hexe"), "{page}");
}

#[tokio::test]
async fn stored_reflection_fires_with_read_url_recent() {
    let shop = shop();
    let raw = format!(
        "GET /search?q=hexe HTTP/1.1\r\nHost: {}\r\n\r\n",
        shop.local_addr()
    );
    let msg = HttpMessage::request(raw.into_bytes());
    let point = discover_with(&msg, DiscoverOptions::default())
        .points
        .into_iter()
        .find(|p| p.name == "q")
        .expect("a point for q");
    let registry = CheckRegistry::builtin().unwrap();
    let check = registry.get("stored-reflection").cloned().unwrap();
    let runner = ScanRunner::new(SendEngine::new(client()));
    let it = InsertionTarget::at_point(shop.target(), msg, point);
    let mut params = CheckParams::new();
    params.set("read_url", b"/recent".to_vec());
    let report = runner
        .run_with_params(&check, &it, &params, "demo", &CancellationToken::new())
        .await
        .expect("the scan runs");
    let Verdict::Matched(issue) = &report.verdict else {
        panic!("stored-reflection did not fire: {:?}", report.verdict);
    };
    assert_eq!(issue.check_id, "stored-reflection");
}
