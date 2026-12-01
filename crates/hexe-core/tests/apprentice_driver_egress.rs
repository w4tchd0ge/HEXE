//! AP6 egress (design note §8.1): with proxy variables pointing at a sink, the
//! built-in driver's real transport still connects to the configured
//! endpoint only. Its own test binary, so setting the environment races no
//! other test.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use hexe_core::actions::replay::CancellationToken;
use hexe_core::apprentice::driver::endpoint::{Endpoint, Policy, SystemResolver};
use hexe_core::apprentice::driver::http::{model_client, HttpTransport, HttpTransportConfig};
use hexe_core::apprentice::driver::run::{self, Ending, RunConfig};
use hexe_core::apprentice::driver::Ask;
use hexe_core::apprentice::{
    AddNoteArgs, ApprenticeTools, EntitySummary, GetEntityArgs, HistoryDigest, InsertionSummary,
    ListPointsArgs, NoteReceipt, QueryHistoryArgs, Tier, ToolError,
};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// A facade with no data: every lookup is not found; recipes are cooked.
struct Empty;

impl ApprenticeTools for Empty {
    async fn query_history(&self, _: QueryHistoryArgs) -> Result<HistoryDigest, ToolError> {
        Ok(HistoryDigest {
            returned: 0,
            truncated: false,
            rows: vec![],
        })
    }
    async fn get_entity(&self, _: GetEntityArgs) -> Result<EntitySummary, ToolError> {
        Err(ToolError::NotFound("nothing".into()))
    }
    async fn list_insertion_points(
        &self,
        _: ListPointsArgs,
    ) -> Result<InsertionSummary, ToolError> {
        Err(ToolError::NotFound("nothing".into()))
    }
    async fn add_note(&self, _: AddNoteArgs) -> Result<NoteReceipt, ToolError> {
        Err(ToolError::NotFound("nothing".into()))
    }
}

async fn counting_sink() -> (SocketAddr, Arc<AtomicUsize>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let h = hits.clone();
    tokio::spawn(async move {
        while let Ok(_s) = l.accept().await {
            h.fetch_add(1, Ordering::SeqCst);
        }
    });
    (addr, hits)
}

fn sse(events: &[serde_json::Value]) -> Vec<u8> {
    let mut body = String::new();
    for e in events {
        body.push_str(&format!("data: {e}\n\n"));
    }
    body.push_str("data: [DONE]\n\n");
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn proxy_variables_change_nothing() {
    let (sink, sink_hits) = counting_sink().await;
    let proxy = format!("http://{sink}");
    for var in [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
    ] {
        std::env::set_var(var, &proxy);
    }
    std::env::remove_var("NO_PROXY");
    std::env::remove_var("no_proxy");

    let replies = [
        sse(
            &[json!({ "choices": [{ "index": 0, "delta": { "tool_calls": [
            { "index": 0, "id": "c1", "function": { "name": "query_history", "arguments": "{}" } }
        ] }, "finish_reason": "tool_calls" }] })],
        ),
        sse(&[
            json!({ "choices": [{ "index": 0, "delta": { "content": "nothing yet" }, "finish_reason": "stop" }] }),
        ]),
    ];
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint_addr = l.local_addr().unwrap();
    let conns = Arc::new(AtomicUsize::new(0));
    let c = conns.clone();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            let n = c.fetch_add(1, Ordering::SeqCst);
            let reply = replies.get(n).cloned().unwrap_or_default();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                loop {
                    let n = s.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    let text = String::from_utf8_lossy(&buf).to_string();
                    if let Some(i) = text.find("\r\n\r\n") {
                        let len: usize = text[..i]
                            .to_ascii_lowercase()
                            .lines()
                            .find_map(|l| l.strip_prefix("content-length:"))
                            .and_then(|v| v.trim().parse().ok())
                            .unwrap_or(0);
                        if buf.len() >= i + 4 + len {
                            break;
                        }
                    }
                }
                let _ = s.write_all(&reply).await;
            });
        }
    });

    let cancel = CancellationToken::new();
    let transport = HttpTransport::new(
        HttpTransportConfig {
            client: model_client(None, Duration::from_secs(5)).unwrap(),
            endpoint: Endpoint::parse(&format!("http://127.0.0.1:{}/v1", endpoint_addr.port()))
                .unwrap(),
            policy: Policy::default(),
            key: None,
            cancel: cancel.clone(),
            head_timeout: Duration::from_secs(5),
            idle_timeout: Duration::from_secs(5),
            max_body: run::MAX_ROUND_BYTES,
        },
        SystemResolver,
    );
    let cfg = RunConfig::new(
        "qwen-test",
        Tier::ReadOnly,
        endpoint_addr.to_string(),
        "/v1/chat/completions",
    );
    let ask = Ask {
        prompt: "anything to test?".into(),
        ..Ask::default()
    };
    let out = run::run(&Empty, &transport, &cfg, &[], &ask, &cancel, |_| {}).await;
    assert_eq!(out.ending, Ending::Done, "{out:?}");
    assert_eq!(conns.load(Ordering::SeqCst), 2);
    let dialled = transport.dialled().lock().unwrap().clone();
    assert_eq!(dialled, vec![endpoint_addr, endpoint_addr]);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(sink_hits.load(Ordering::SeqCst), 0, "no proxy was used");
}
