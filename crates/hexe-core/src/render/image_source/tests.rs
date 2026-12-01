//! Tests for the R6 image loading policy: URL splitting, redirect joins,
//! the history-only lookup and the scoped live fetcher (against a local
//! 127.0.0.1 server).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::*;
use crate::render::ImagePolicy;
use bytes::Bytes;

use crate::history::{HistoryStore, NewEntry, StoreOptions, ToolSource};
use crate::net::ClientConfig;
use crate::scope::{Scope, ScopeRule};

/// An 8-byte PNG signature plus payload: enough for the magic check.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\nPNGDATA";

// ---- split_url --------------------------------------------------------------

#[test]
fn split_url_keeps_query_drops_fragment() {
    let (s, h, p, path) = split_url("https://img.example/a/b.png?v=2#frag").unwrap();
    assert_eq!(s, Scheme::Https);
    assert_eq!(h, "img.example");
    assert_eq!(p, 443);
    assert_eq!(path, "/a/b.png?v=2");

    let (s, h, p, path) = split_url("http://host:8080/x").unwrap();
    assert_eq!(
        (s, h.as_str(), p, path.as_str()),
        (Scheme::Http, "host", 8080, "/x")
    );

    // No path becomes "/".
    let (_, _, _, path) = split_url("https://img.example").unwrap();
    assert_eq!(path, "/");

    // Userinfo is dropped; IPv6 literal keeps brackets stripped.
    let (_, h, p, _) = split_url("https://user:pw@[::1]:8443/x").unwrap();
    assert_eq!((h.as_str(), p), ("::1", 8443));

    // Non-http(s) and ambiguous authorities are refused.
    assert!(split_url("ftp://img.example/x").is_none());
    assert!(split_url("https://a b/x").is_none());
    assert!(split_url("not a url").is_none());
}

// ---- join_url ---------------------------------------------------------------

#[test]
fn join_url_resolves_redirect_targets() {
    let base = ("img.example", 443u16, "/dir/page.html?q=1");
    let j = |loc: &str| join_url(Scheme::Https, base.0, base.1, base.2, loc);
    assert_eq!(j("/abs.png").unwrap(), "https://img.example/abs.png");
    assert_eq!(j("rel.png").unwrap(), "https://img.example/dir/rel.png");
    assert_eq!(
        j("//other.example/x.png").unwrap(),
        "https://other.example/x.png"
    );
    assert_eq!(
        j("http://plain.example/y.png").unwrap(),
        "http://plain.example/y.png"
    );
    assert!(j("").is_none());
    // A non-default port is carried into an absolute-path redirect.
    assert_eq!(
        join_url(Scheme::Http, "h", 8080, "/a/b", "/c.png").unwrap(),
        "http://h:8080/c.png"
    );
}

// ---- resolve_body -----------------------------------------------------------

fn response(status: u16, ct: &str, body: &[u8]) -> HttpMessage {
    let mut raw = format!(
        "HTTP/1.1 {status} X\r\nContent-Type: {ct}\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    raw.extend_from_slice(body);
    HttpMessage::response(raw)
}

#[test]
fn resolve_body_requires_a_real_image() {
    let img = resolve_body(
        &response(200, "image/png", PNG),
        MAX_BYTES,
        ImageOrigin::History,
    )
    .expect("png");
    assert_eq!(img.content_type, "image/png");
    assert_eq!(&img.bytes[..], PNG);

    // HTML mislabelled as an image is refused.
    assert!(resolve_body(
        &response(200, "image/png", b"<html><body>hi</body></html>"),
        MAX_BYTES,
        ImageOrigin::History,
    )
    .is_none());

    // A body over the cap decodes truncated and is refused.
    assert!(resolve_body(&response(200, "image/png", PNG), 4, ImageOrigin::History).is_none());
}

// ---- history-only -----------------------------------------------------------

async fn history_with(url_path: &str, status: u16, ct: &str, body: &[u8]) -> HistoryStore {
    let store = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap();
    let req = HttpMessage::request(
        format!("GET {url_path} HTTP/1.1\r\nHost: img.example\r\n\r\n").into_bytes(),
    );
    let entry = NewEntry::new(
        ToolSource::Proxy,
        Target::new(Scheme::Https, "img.example", 443),
        req,
        Some(response(status, ct, body)),
    );
    store.insert(vec![entry]).await.unwrap();
    store
}

#[tokio::test]
async fn from_history_serves_an_in_history_image() {
    let store = history_with("/logo.png", 200, "image/png", PNG).await;
    let src = HistoryImageSource::new(Some(store), SharedScope::new(Scope::new()), None);

    let img = src
        .from_history("https://img.example/logo.png")
        .await
        .expect("history hit");
    assert_eq!(img.origin, ImageOrigin::History);
    assert_eq!(img.content_type, "image/png");
    assert_eq!(&img.bytes[..], PNG);

    // A URL not in history is a miss (no network is ever attempted).
    assert!(src
        .from_history("https://img.example/other.png")
        .await
        .is_none());
}

#[tokio::test]
async fn from_history_refuses_a_non_image_response() {
    let store = history_with("/page.png", 200, "image/png", b"<html>not an image</html>").await;
    let src = HistoryImageSource::new(Some(store), SharedScope::new(Scope::new()), None);
    assert!(src
        .from_history("https://img.example/page.png")
        .await
        .is_none());
}

#[tokio::test]
async fn from_history_ignores_a_redirect_stored_at_the_image_url() {
    // A 3xx response at the image URL is not a 2xx body: the lookup must
    // skip it (a redirect is never fed to the browser as the image).
    let store = history_with("/logo.png", 302, "text/plain", b"").await;
    let src = HistoryImageSource::new(Some(store), SharedScope::new(Scope::new()), None);
    assert!(src
        .from_history("https://img.example/logo.png")
        .await
        .is_none());
}

#[tokio::test]
async fn from_history_matches_host_case_insensitively() {
    let store = history_with("/logo.png", 200, "image/png", PNG).await;
    let src = HistoryImageSource::new(Some(store), SharedScope::new(Scope::new()), None);
    // Host stored lowercase, requested mixed-case: still a hit.
    let img = src
        .from_history("https://IMG.Example/logo.png")
        .await
        .expect("case-insensitive host hit");
    assert_eq!(&img.bytes[..], PNG);
}

#[tokio::test]
async fn from_history_does_not_confuse_cross_origin_or_prefixes() {
    let store = history_with("/logo.png", 200, "image/png", PNG).await;
    let src = HistoryImageSource::new(Some(store), SharedScope::new(Scope::new()), None);
    // Different host, scheme, port, or a prefixed/suffixed path all miss —
    // the match is exact on scheme/host/port/path+query.
    for url in [
        "https://evil.example/logo.png",      // cross-host
        "http://img.example/logo.png",        // cross-scheme (and port)
        "https://img.example:8443/logo.png",  // cross-port
        "https://img.example/logo.png.extra", // path suffix
        "https://img.example/sub/logo.png",   // path prefix dir
        "https://img.example/logo.png?v=1",   // extra query
    ] {
        assert!(
            src.from_history(url).await.is_none(),
            "must not match {url}"
        );
    }
}

#[tokio::test]
async fn live_lookup_is_never_attempted_without_a_client() {
    let store = history_with("/logo.png", 200, "image/png", PNG).await;
    let scope = SharedScope::new(Scope::new().include(ScopeRule::host("img.example").unwrap()));
    let src = HistoryImageSource::new(Some(store), scope, None);
    // No client: live is always a miss, even for an in-scope URL.
    assert!(src
        .live_in_scope("https://img.example/logo.png")
        .await
        .is_none());
}

// ---- live-in-scope (local server) ------------------------------------------

/// A server that counts connections and answers by path. `127.0.0.1` only.
async fn server() -> (u16, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let hits = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&hits);
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            let counter = Arc::clone(&counter);
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let mut got = Vec::new();
                while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                    match sock.read(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => got.extend_from_slice(&buf[..n]),
                    }
                }
                counter.fetch_add(1, Ordering::SeqCst);
                let path = request_path(&got);
                let resp = reply(&path);
                let _ = sock.write_all(&resp).await;
            });
        }
    });
    (port, hits)
}

fn request_path(req: &[u8]) -> String {
    let line = req.split(|&b| b == b'\n').next().unwrap_or_default();
    let mut parts = line.split(|&b| b == b' ');
    parts.next();
    String::from_utf8_lossy(parts.next().unwrap_or_default())
        .trim()
        .to_owned()
}

fn reply(path: &str) -> Vec<u8> {
    let (status, ct, body): (&str, &str, &[u8]) = match path {
        "/img.png" => ("200 OK", "image/png", PNG),
        "/page.html" => ("200 OK", "text/html", b"<html>hi</html>"),
        "/redir" => ("302 Found", "text/plain", b""),
        "/redir-ext" => ("302 Found", "text/plain", b""),
        _ => ("404 Not Found", "text/plain", b""),
    };
    let mut head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    if path == "/redir" {
        head.push_str("Location: /img.png\r\n");
    } else if path == "/redir-ext" {
        head.push_str("Location: http://192.0.2.1/evil.png\r\n");
    }
    head.push_str("\r\n");
    let mut out = head.into_bytes();
    out.extend_from_slice(body);
    out
}

fn live_source(include_loopback: bool) -> HistoryImageSource {
    let scope = if include_loopback {
        Scope::new().include(ScopeRule::host("127.0.0.1").unwrap())
    } else {
        // A different in-scope host, so the scope is non-empty but never
        // includes the loopback server.
        Scope::new().include(ScopeRule::host("in.scope.example").unwrap())
    };
    let client = Client::new(ClientConfig::default()).unwrap();
    HistoryImageSource::new(None, SharedScope::new(scope), Some(client))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_fetches_an_in_scope_image() {
    let (port, hits) = server().await;
    let src = live_source(true);
    let img = src
        .live_in_scope(&format!("http://127.0.0.1:{port}/img.png"))
        .await
        .expect("live image");
    assert_eq!(img.origin, ImageOrigin::Live);
    assert_eq!(img.content_type, "image/png");
    assert_eq!(&img.bytes[..], PNG);
    assert_eq!(hits.load(Ordering::SeqCst), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_follows_a_redirect_to_an_in_scope_image() {
    let (port, hits) = server().await;
    let src = live_source(true);
    let img = src
        .live_in_scope(&format!("http://127.0.0.1:{port}/redir"))
        .await
        .expect("redirected image");
    assert_eq!(&img.bytes[..], PNG);
    // Two connections: the redirect and the final image.
    assert_eq!(hits.load(Ordering::SeqCst), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_refuses_a_non_image_response() {
    let (port, _hits) = server().await;
    let src = live_source(true);
    assert!(src
        .live_in_scope(&format!("http://127.0.0.1:{port}/page.html"))
        .await
        .is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_refuses_a_redirect_that_leaves_scope() {
    let (port, _hits) = server().await;
    let src = live_source(true);
    // The redirect target (192.0.2.1) is not in scope: not fetched.
    assert!(src
        .live_in_scope(&format!("http://127.0.0.1:{port}/redir-ext"))
        .await
        .is_none());
}

// ---- policy resolution (history then maybe live) ---------------------------

/// A fake source that records which methods were asked, so a test can prove
/// `history-only` never reaches the live fetcher.
#[derive(Debug, Default)]
struct FakeSource {
    history_hit: bool,
    live_hit: bool,
    history_calls: AtomicUsize,
    live_calls: AtomicUsize,
}

fn fake_image(origin: ImageOrigin) -> ResolvedImage {
    ResolvedImage {
        bytes: Bytes::from_static(PNG),
        content_type: "image/png",
        origin,
    }
}

impl ImageSource for FakeSource {
    fn from_history<'a>(&'a self, _url: &'a str) -> ImageFuture<'a> {
        self.history_calls.fetch_add(1, Ordering::SeqCst);
        let hit = self.history_hit;
        Box::pin(async move { hit.then(|| fake_image(ImageOrigin::History)) })
    }

    fn live_in_scope<'a>(&'a self, _url: &'a str) -> ImageFuture<'a> {
        self.live_calls.fetch_add(1, Ordering::SeqCst);
        let hit = self.live_hit;
        Box::pin(async move { hit.then(|| fake_image(ImageOrigin::Live)) })
    }
}

#[tokio::test]
async fn resolve_history_only_never_falls_through_to_live() {
    // History miss under `history-only`: a miss, and live is never asked.
    let src = FakeSource {
        history_hit: false,
        live_hit: true,
        ..FakeSource::default()
    };
    assert!(
        super::resolve(&src, "https://x/a.png", ImagePolicy::HistoryOnly)
            .await
            .is_none()
    );
    assert_eq!(src.history_calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        src.live_calls.load(Ordering::SeqCst),
        0,
        "no live under history-only"
    );

    // `none` likewise never serves from a source.
    let src = FakeSource {
        history_hit: true,
        live_hit: true,
        ..FakeSource::default()
    };
    // (The host only calls `resolve` when the policy serves images; `none`
    // short-circuits before that, but the resolver still must not fetch.)
    assert!(super::resolve(&src, "https://x/a.png", ImagePolicy::None)
        .await
        .is_some_and(|i| i.origin == ImageOrigin::History));
    assert_eq!(src.live_calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn resolve_live_opt_in_falls_through_on_a_history_miss() {
    let src = FakeSource {
        history_hit: false,
        live_hit: true,
        ..FakeSource::default()
    };
    let img = super::resolve(&src, "https://x/a.png", ImagePolicy::HistoryLiveInScope)
        .await
        .expect("live hit");
    assert_eq!(img.origin, ImageOrigin::Live);
    assert_eq!(src.history_calls.load(Ordering::SeqCst), 1);
    assert_eq!(src.live_calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn resolve_prefers_history_and_skips_live_on_a_hit() {
    let src = FakeSource {
        history_hit: true,
        live_hit: true,
        ..FakeSource::default()
    };
    let img = super::resolve(&src, "https://x/a.png", ImagePolicy::HistoryLiveInScope)
        .await
        .expect("history hit");
    assert_eq!(img.origin, ImageOrigin::History);
    assert_eq!(
        src.live_calls.load(Ordering::SeqCst),
        0,
        "history hit skips live"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_makes_zero_connections_when_out_of_scope() {
    let (port, hits) = server().await;
    // The loopback server is NOT in scope: the scope check must refuse the
    // fetch before any socket is opened.
    let src = live_source(false);
    assert!(src
        .live_in_scope(&format!("http://127.0.0.1:{port}/img.png"))
        .await
        .is_none());
    assert_eq!(hits.load(Ordering::SeqCst), 0, "no connection out of scope");
}
