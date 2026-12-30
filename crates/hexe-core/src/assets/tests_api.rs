//! API descriptions in the store (OPENAPI): filed once, beside what other
//! tools found, removed and restored with their URL, refused where they do
//! not belong.
#![allow(clippy::unwrap_used, clippy::expect_used)] // test code: failures should be loud

use super::*;
use crate::surface::DiscoveredNode;

const SPEC: &str = r##"
openapi: 3.0.0
info: {title: T}
paths:
  /admin:
    get: {}
    post: {summary: Make one}
  /users/{id}:
    delete: {}
  /find?kind=a:
    get: {}
"##;
const FFUF_WWW: &[u8] = include_bytes!("../../tests/fixtures/assets/ffuf_www.json");

async fn empty() -> AssetStore {
    AssetStore::open_in_memory(AssetOptions::default())
        .await
        .unwrap()
}

fn ask(text: &str, server: &str) -> ApiImport {
    ApiImport {
        source: ApiSource::read("api.yaml".into(), None, text.as_bytes()).unwrap(),
        server: server.into(),
    }
}

async fn nodes(s: &AssetStore) -> Vec<DiscoveredNode> {
    s.discovered_nodes(10_000).await.unwrap().0
}

fn methods(n: &DiscoveredNode) -> Vec<&str> {
    let mut m: Vec<&str> = n.described.iter().map(|m| m.as_str()).collect();
    m.sort_unstable();
    m
}

#[tokio::test]
async fn the_same_file_twice_changes_nothing() {
    let s = empty().await;
    let a = ask(SPEC, "https://api.example/v1/");
    let one = s.import_api(a.clone()).await.unwrap();
    assert_eq!((one.new, one.updated, one.unchanged), (4, 0, 0));
    assert_eq!(one.import.format, ImportFormat::OpenApi);
    assert_eq!(one.import.counts.urls_kept, 3);
    let before = nodes(&s).await;
    let two = s.import_api(a).await.unwrap();
    assert_eq!((two.new, two.updated, two.unchanged), (0, 0, 4));
    assert_eq!(nodes(&s).await, before);
    assert_eq!(s.imports().await.unwrap().len(), 1);
    assert_eq!(s.hosts().await.unwrap().len(), 1);
    assert_eq!(s.services(None).await.unwrap().len(), 1);

    let admin = before.iter().find(|n| n.path == "/v1/admin").unwrap();
    assert_eq!(methods(admin), ["GET", "POST"]);
    assert_eq!((admin.source.as_str(), admin.status), (API_SOURCE, None));
    assert!(before.iter().any(|n| n.path == "/v1/users/{id}"));

    // A newer file updates what it changes and adds what is new.
    let newer = SPEC.replace("Make one", "Make two") + "  /new: {get: {}}\n";
    let three = s
        .import_api(ask(&newer, "https://api.example/v1"))
        .await
        .unwrap();
    assert_eq!((three.new, three.updated, three.unchanged), (1, 1, 3));
    // Another address files them there too.
    let four = s
        .import_api(ask(SPEC, "http://127.0.0.1:8080"))
        .await
        .unwrap();
    assert_eq!(four.new, 4);
    assert_ne!(four.service, one.service);
}

#[tokio::test]
async fn an_operation_joins_what_a_tool_found() {
    let s = empty().await;
    s.import_bytes_with(
        "ffuf.json",
        FFUF_WWW.to_vec(),
        OriginPolicy::Decided {
            add: vec![("www.example".into(), 443), ("www.example".into(), 80)],
        },
    )
    .await
    .unwrap();
    let hit = nodes(&s)
        .await
        .into_iter()
        .find(|n| n.origin.port == 443 && !n.path.is_empty())
        .unwrap();
    let count = nodes(&s).await.len();
    let text = format!("openapi: 3.0.0\npaths: {{'{}': {{post: {{}}}}}}", hit.path);
    let done = s
        .import_api(ask(&text, "https://www.example"))
        .await
        .unwrap();
    assert_eq!(done.new, 1);
    let now = nodes(&s).await;
    assert_eq!(now.len(), count, "no second row");
    let joined = now
        .iter()
        .find(|n| n.path == hit.path && n.origin == hit.origin)
        .unwrap();
    assert_eq!((&joined.source, joined.status), (&hit.source, hit.status));
    assert_eq!(methods(joined), ["POST"]);
    assert!(!joined.only_described());
}

#[tokio::test]
async fn an_operation_opens_from_its_path() {
    let s = empty().await;
    s.import_api(ask(SPEC, "https://api.example"))
        .await
        .unwrap();
    let at = |u: &str| {
        let (s, u) = (s.clone(), u.to_owned());
        async move { s.api_operations(u).await.unwrap() }
    };
    let ops = at("https://api.example/admin").await;
    let names: Vec<_> = ops
        .iter()
        .map(|o| (o.method.as_str(), o.summary.as_str()))
        .collect();
    assert_eq!(names, [("GET", ""), ("POST", "Make one")]);
    assert_eq!(
        at("https://api.example/users/{id}").await[0].sketch.path,
        ["1"]
    );
    // The Map's row has no query; the stored URL has.
    assert_eq!(
        at("https://api.example/find").await[0].url,
        "https://api.example/find?kind=a"
    );
    assert!(at("https://api.example/adm").await.is_empty());
}

#[tokio::test]
async fn operations_go_and_come_back_with_their_url() {
    let s = empty().await;
    let done = s
        .import_api(ask(SPEC, "https://api.example"))
        .await
        .unwrap();
    let before = nodes(&s).await;
    let host = s.hosts().await.unwrap()[0].id;
    s.remove(
        vec![RemoveTarget::Host {
            asset: Some(host),
            names: vec![],
        }],
        0,
    )
    .await
    .unwrap();
    assert!(nodes(&s).await.is_empty());
    assert!(s
        .api_operations("https://api.example/admin".into())
        .await
        .unwrap()
        .is_empty());
    // The freed ids are taken before the undo.
    s.import_api(ask(SPEC, "https://other.example"))
        .await
        .unwrap();
    s.restore_removed().await.unwrap();
    let mut now = nodes(&s).await;
    now.retain(|n| n.origin.host == "api.example");
    assert_eq!(now.len(), before.len());
    for (a, b) in now.iter().zip(&before) {
        assert_eq!((&a.path, methods(a)), (&b.path, methods(b)));
    }
    assert_eq!(done.new, 4);
}

#[tokio::test]
async fn the_address_has_to_be_one_place() {
    for bad in [
        "",
        "/v1",
        "api.example",
        "ftp://a.example",
        "https:///v1",
        "https://{host}/v1",
        "https://a.example/{version}",
        "https://a.example/x?y",
        "https://u:p@a.example",
        "https://a.example/\r\nHost: b",
    ] {
        assert!(api_server(bad).is_err(), "{bad:?}");
        let s = empty().await;
        assert!(s.import_api(ask(SPEC, bad)).await.is_err(), "{bad:?}");
        assert!(s.imports().await.unwrap().is_empty());
    }
    assert_eq!(
        api_server(" https://A.example:443/v1// ")
            .unwrap()
            .to_string(),
        "https://a.example/v1"
    );
}

#[tokio::test]
async fn the_scan_import_names_the_right_one() {
    let s = empty().await;
    let e = s.import_bytes("api.yaml", SPEC.into()).await.unwrap_err();
    assert!(
        matches!(e, AssetsError::WrongFile(sniff::Sniffed::ApiDescription)),
        "{e}"
    );
}

/// From traffic: a compressed body is read, and the address it came from is
/// offered first; what is no description says so.
#[test]
fn a_response_is_read_with_its_own_address() {
    let doc = r#"{"openapi":"3.1.0","servers":[{"url":"/v2"}],"paths":{"/a":{"get":{}}}}"#;
    let msg = |b: &str| {
        crate::http::HttpMessage::response(
            format!(
                "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{b}\r\n0\r\n\r\n",
                b.len()
            )
            .into_bytes(),
        )
    };
    let url = "https://api.example:8443/docs/openapi.json".to_owned();
    let s = ApiSource::response(url.clone(), &msg(doc)).unwrap();
    assert_eq!(s.servers(), ["https://api.example:8443/v2"]);
    let err = ApiSource::response(url, &msg("<html>")).unwrap_err();
    assert!(err.to_string().ends_with("nothing was imported"), "{err}");
}

#[test]
fn a_file_that_is_missing_or_a_folder_says_so() {
    let dir = tempfile::tempdir().unwrap();
    assert!(matches!(
        ApiSource::file(dir.path()),
        Err(AssetsError::NotAFile(_))
    ));
    let none = dir.path().join("no.yaml");
    assert!(matches!(
        ApiSource::file(&none),
        Err(AssetsError::NotFound(_))
    ));
}
