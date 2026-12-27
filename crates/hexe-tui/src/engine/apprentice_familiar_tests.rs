//! T2-A: a Familiar session's MCP stream against the real engine, over FT1's
//! in-memory provider: handshake, mux, then tools from the project's stores,
//! with the tier gate, the allow-list, the cage and the policy all in place.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use hexe_core::apprentice::tier3::AutonomyPosture;
use hexe_core::familiar::{
    read_frame, tag, write_frame, BindResponse, Channel, FamiliarListener, FixedBindContext, Hello,
    MemoryListener, MUX_TAGS, PROTO_VERSION,
};
use hexe_core::history::{NewEntry, ToolSource};
use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};
use hexe_core::scope::{Scope, ScopeRule};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::task::JoinHandle;

use super::*;
use crate::engine::EngineHandle;
use crate::testkit::engine::RealEngine;

const TOKEN: &str = "t2-a-engine-token";
const T: Duration = Duration::from_secs(5);

/// A loopback origin answering `200 ok` and counting connections.
async fn origin() -> (u16, Arc<AtomicUsize>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let hits = Arc::new(AtomicUsize::new(0));
    let h = hits.clone();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            h.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 1024];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut chunk).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(chunk.get(..n).unwrap_or_default()),
                    }
                }
                let _ = s
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    )
                    .await;
            });
        }
    });
    (port, hits)
}

fn entry_to(port: u16) -> NewEntry {
    let req = format!("GET /familiar?id=1 HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n");
    NewEntry::new(
        ToolSource::Proxy,
        Target::new(Scheme::Http, "127.0.0.1", port),
        HttpMessage::request(req.into_bytes()),
        Some(HttpMessage::response(
            b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_vec(),
        )),
    )
}

/// The far end of a served session: an MCP client over the mux.
struct Peer {
    _channel: Channel,
    mcp: StreamEndpoint,
    buf: Vec<u8>,
}

impl Peer {
    async fn line(&mut self) -> Value {
        loop {
            if let Some(pos) = self.buf.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = self.buf.drain(..=pos).collect();
                return serde_json::from_slice(&line).unwrap();
            }
            let more = tokio::time::timeout(crate::testkit::engine::WAIT, self.mcp.recv())
                .await
                .expect("a response in time")
                .expect("the stream is open");
            self.buf.extend(more);
        }
    }

    async fn send(&self, request: Value) {
        let mut line = request.to_string().into_bytes();
        line.push(b'\n');
        self.mcp.send(line).await.unwrap();
    }

    async fn rpc(&mut self, request: Value) -> Value {
        self.send(request).await;
        self.line().await
    }

    async fn list(&mut self) -> Vec<String> {
        let v = self
            .rpc(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }))
            .await;
        v["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect()
    }

    fn call_line(name: &str, arguments: Value) -> Value {
        json!({
            "jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": { "name": name, "arguments": arguments },
        })
    }

    async fn call(&mut self, name: &str, arguments: Value) -> Value {
        self.rpc(Self::call_line(name, arguments)).await
    }
}

/// Binds one in-memory Familiar session and serves its MCP stream from the
/// engine at `tier`, the bind allowing `allowed`.
async fn session(
    handle: &EngineHandle,
    tier: Tier,
    allowed: Vec<String>,
    policy: Arc<AutonomyPolicy>,
) -> (Peer, JoinHandle<Result<(), McpServeError>>) {
    let (mut listener, dialer) = MemoryListener::new();
    let provider = FixedBindContext::new(
        TOKEN,
        BindContext {
            allowed_tools: allowed,
            ..BindContext::default()
        },
    );
    let handle = handle.clone();
    let served = tokio::spawn(async move {
        let (r, w) = listener.accept().await.unwrap();
        let session = familiar::accept(r, w, &provider).await.unwrap();
        let service = handle
            .apprentice()
            .familiar_mcp(&session.context, tier, policy)
            .unwrap();
        // The session (its mux) lives as long as the service.
        let _channel = session.channel;
        service.serve(session.mcp).await
    });

    let (mut r, mut w) = tokio::io::split(dialer.dial().await.unwrap());
    let hello = Hello {
        proto_version: PROTO_VERSION,
        token: TOKEN.into(),
    };
    write_frame(&mut w, tag::HANDSHAKE, &serde_json::to_vec(&hello).unwrap())
        .await
        .unwrap();
    let reply = read_frame(&mut r).await.unwrap();
    assert!(matches!(
        serde_json::from_slice(&reply.payload).unwrap(),
        BindResponse::Ok(_)
    ));
    let (channel, mut streams) = Channel::start(r, w, &MUX_TAGS);
    let peer = Peer {
        _channel: channel,
        mcp: streams.remove(&tag::MCP).unwrap(),
        buf: Vec::new(),
    };
    (peer, served)
}

fn policy() -> Arc<AutonomyPolicy> {
    Arc::new(AutonomyPolicy::new(AutonomyPosture::default()))
}

fn unknown_tool(v: &Value, name: &str) -> bool {
    v["error"]["code"] == -32602 && v["error"]["message"] == format!("unknown tool `{name}`")
}

async fn wait_for(mut f: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + crate::testkit::engine::WAIT;
    while !f() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "condition never held"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// An engine with one stored row to `127.0.0.1:<origin>`, that host in scope.
async fn rig() -> (RealEngine, EngineHandle, u16, Arc<AtomicUsize>) {
    let (port, hits) = origin().await;
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    handle
        .history()
        .unwrap()
        .insert(vec![entry_to(port)])
        .await
        .unwrap();
    handle
        .scope()
        .set(Scope::new().include(ScopeRule::host("127.0.0.1").unwrap()));
    (rig, handle, port, hits)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_read_only_familiar_reads_the_store_and_cannot_send() {
    let (rig, handle, port, hits) = rig().await;
    // The bind allows everything a worker could ever be offered: the tier
    // still decides.
    let allowed = familiar::offered_tool_names(Tier::Send);
    let (mut peer, served) = session(&handle, Tier::ReadOnly, allowed, policy()).await;

    let listed = peer.list().await;
    assert!(listed.iter().any(|n| n == "query_history"), "{listed:?}");
    for name in ["send_request", "run_check", "run_tool"] {
        assert!(!listed.iter().any(|n| n == name), "{name} at Tier 1");
    }

    // A read tool answers from the real project store, as a bounded digest.
    let out = peer.call("query_history", json!({ "limit": 5 })).await;
    assert_eq!(out["result"]["isError"], false, "{out}");
    let rows = out["result"]["structuredContent"]["rows"]
        .as_array()
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["path"], "/familiar?id=1");
    assert_eq!(rows[0]["source"], "proxy");

    // No target-touching tool can be named at the read-only tier.
    let url = format!("http://127.0.0.1:{port}/x");
    let out = peer.call("send_request", json!({ "url": url })).await;
    assert!(unknown_tool(&out, "send_request"), "{out}");
    let out = peer
        .call(
            "run_check",
            json!({ "request_id": 1, "check_id": "reflected-input" }),
        )
        .await;
    assert!(unknown_tool(&out, "run_check"), "{out}");
    let out = peer
        .call(
            "run_tool",
            json!({ "action": "nmap", "host": "127.0.0.1", "port": port }),
        )
        .await;
    assert!(unknown_tool(&out, "run_tool"), "{out}");
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(hits.load(Ordering::SeqCst), 0, "the target was contacted");

    // The calls are activity lines like any other caller's.
    let activity = handle.apprentice().snapshot().activity;
    assert!(activity.iter().any(|a| a.kind == "familiar"));
    assert!(activity.iter().any(|a| a.kind == "query_history"));

    drop(peer);
    tokio::time::timeout(crate::testkit::engine::WAIT, served)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    rig.shutdown(T).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_worker_at_the_send_tier_sends_through_the_cage_and_the_policy() {
    let (rig, handle, port, hits) = rig().await;
    let (out_port, out_hits) = origin().await;
    let policy = policy();
    let allowed = familiar::offered_tool_names(Tier::Send);
    let (mut peer, served) = session(&handle, Tier::Send, allowed, policy.clone()).await;

    let listed = peer.list().await;
    for name in ["query_history", "send_request", "run_check", "run_tool"] {
        assert!(listed.iter().any(|n| n == name), "{name}: {listed:?}");
    }
    // Never an operator-card, memory, task or planning tool.
    for name in ["add_note", "cook_recipe", "memory_write", "record_intent"] {
        assert!(!listed.iter().any(|n| n == name), "{name} offered");
    }

    // In scope, safe method: sent, recorded as the agent's own row, and the
    // answer is a digest (no response bytes).
    let url = format!("http://127.0.0.1:{port}/x");
    let out = peer.call("send_request", json!({ "url": url })).await;
    assert_eq!(out["result"]["isError"], false, "{out}");
    let sent = &out["result"]["structuredContent"];
    assert_eq!(sent["sent"], true, "{out}");
    assert_eq!(sent["status"], 200);
    assert!(sent.get("body").is_none() && sent.get("response").is_none());
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    // Out of scope: dropped by the cage in HEXE's code, never dialled. The
    // scope the Familiar was told at bind plays no part.
    handle.scope().set(
        Scope::new().include(
            ScopeRule::host("127.0.0.1")
                .unwrap()
                .with_ports(&port.to_string())
                .unwrap(),
        ),
    );
    let url = format!("http://127.0.0.1:{out_port}/x");
    let out = peer.call("send_request", json!({ "url": url })).await;
    let dropped = &out["result"]["structuredContent"];
    assert_eq!(dropped["sent"], false, "{out}");
    assert!(dropped["dropped"].is_string(), "{out}");
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(
        out_hits.load(Ordering::SeqCst),
        0,
        "out of scope was dialled"
    );

    // In scope, state-changing: held by the policy for the operator; the
    // Familiar hanging up withdraws it and nothing is sent.
    let url = format!("http://127.0.0.1:{port}/cart");
    peer.send(Peer::call_line(
        "send_request",
        json!({ "url": url, "method": "POST", "body": "qty=1" }),
    ))
    .await;
    wait_for(|| policy.pending_count() == 1).await;
    assert_eq!(hits.load(Ordering::SeqCst), 1, "a held send was sent");
    drop(peer);
    let _ = tokio::time::timeout(crate::testkit::engine::WAIT, served)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        policy.pending_count(),
        0,
        "the held send outlived its asker"
    );
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(hits.load(Ordering::SeqCst), 1, "a withdrawn send was sent");

    rig.shutdown(T).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_bind_allow_list_narrows_the_engines_worker_offer() {
    let (rig, handle, port, hits) = rig().await;
    // The send tier, but this bind allows reads only (plus names no worker
    // is offered, which must not appear).
    let allowed = vec![
        "query_history".to_owned(),
        "add_note".to_owned(),
        "memory_write".to_owned(),
    ];
    let (mut peer, _served) = session(&handle, Tier::Send, allowed, policy()).await;
    assert_eq!(peer.list().await, ["query_history"]);
    let url = format!("http://127.0.0.1:{port}/x");
    let out = peer.call("send_request", json!({ "url": url })).await;
    assert!(unknown_tool(&out, "send_request"), "{out}");
    let out = peer
        .call("add_note", json!({ "node": "request:1", "body": "b" }))
        .await;
    assert!(unknown_tool(&out, "add_note"), "{out}");
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(hits.load(Ordering::SeqCst), 0);
    drop(peer);
    rig.shutdown(T).await;
}
