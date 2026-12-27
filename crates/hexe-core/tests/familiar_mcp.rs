//! T2-A: the Familiar's MCP stream reaches the Apprentice tool dispatcher.
//!
//! Each test runs a whole session over FT1's own providers (handshake, then
//! mux, then MCP on stream `0x01`): an in-qube-style client lists and calls
//! tools, and the gates hold. The facade here is a canned worker; the
//! engine's real one is exercised by `hexe-tui`'s own tests.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use hexe_core::apprentice::tools::{
    AddNoteArgs, ApprenticeTools, CanaryArgs, CanaryDigest, CanaryView, EntitySummary,
    GetEntityArgs, HistoryDigest, HistoryHit, InsertionSummary, ListPointsArgs, NoteReceipt,
    OastArgs, OastDigest, QueryHistoryArgs, RunToolArgs, RunToolOutcome, ScanArgs, ScanDigest,
    SendOutcome, SendRequestArgs, ToolError,
};
use hexe_core::apprentice::{Role, Tier};
use hexe_core::familiar::{
    self, read_frame, tag, write_frame, BindContext, BindResponse, Channel, FamiliarListener,
    FixedBindContext, Hello, LoopbackListener, McpServeError, MemoryListener, StreamEndpoint,
    MUX_TAGS, PROTO_VERSION,
};
use serde_json::{json, Value};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::Notify;

const TOKEN: &str = "t2-a-token";
const T: Duration = Duration::from_secs(5);

/// A canned facade. Counts every call that would touch the target.
struct Canned {
    role: Role,
    sends: AtomicUsize,
    tool_runs: AtomicUsize,
    scans: AtomicUsize,
    oasts: AtomicUsize,
    canaries: AtomicUsize,
    gone: AtomicUsize,
    /// When set, `query_history` waits here like a held send.
    park: Option<Arc<Notify>>,
    /// Calls that reached `query_history`.
    queries: AtomicUsize,
}

impl Canned {
    fn new(role: Role) -> Arc<Self> {
        Arc::new(Canned {
            role,
            sends: AtomicUsize::new(0),
            tool_runs: AtomicUsize::new(0),
            scans: AtomicUsize::new(0),
            oasts: AtomicUsize::new(0),
            canaries: AtomicUsize::new(0),
            gone: AtomicUsize::new(0),
            park: None,
            queries: AtomicUsize::new(0),
        })
    }

    fn touched(&self) -> usize {
        self.sends.load(Ordering::SeqCst)
            + self.tool_runs.load(Ordering::SeqCst)
            + self.scans.load(Ordering::SeqCst)
    }
}

impl ApprenticeTools for Canned {
    fn client_gone(&self) {
        self.gone.fetch_add(1, Ordering::SeqCst);
        if let Some(park) = &self.park {
            park.notify_one();
        }
    }

    async fn query_history(&self, _args: QueryHistoryArgs) -> Result<HistoryDigest, ToolError> {
        self.queries.fetch_add(1, Ordering::SeqCst);
        if let Some(park) = &self.park {
            park.notified().await;
        }
        Ok(HistoryDigest {
            returned: 1,
            truncated: false,
            rows: vec![HistoryHit {
                id: 7,
                source: "proxy".into(),
                method: "GET".into(),
                origin: "https://shop.example".into(),
                path: "/cart".into(),
                status: Some(200),
                mime: Some("html".into()),
                request_len: 42,
            }],
        })
    }

    async fn get_entity(&self, _args: GetEntityArgs) -> Result<EntitySummary, ToolError> {
        Err(ToolError::NotFound("no graph in this test".into()))
    }

    async fn list_insertion_points(
        &self,
        _args: ListPointsArgs,
    ) -> Result<InsertionSummary, ToolError> {
        Err(ToolError::NotFound("no rows in this test".into()))
    }

    async fn add_note(&self, _args: AddNoteArgs) -> Result<NoteReceipt, ToolError> {
        Err(ToolError::Unavailable("no notes in this test".into()))
    }

    async fn send_request(&self, _args: SendRequestArgs) -> Result<SendOutcome, ToolError> {
        self.sends.fetch_add(1, Ordering::SeqCst);
        Ok(SendOutcome {
            sent: true,
            dropped: None,
            mutating: false,
            awaited_confirm: false,
            status: Some(200),
            response_len: Some(2),
            history_id: Some(8),
        })
    }

    async fn run_tool(&self, _args: RunToolArgs) -> Result<RunToolOutcome, ToolError> {
        self.tool_runs.fetch_add(1, Ordering::SeqCst);
        Err(ToolError::Unavailable("no runner in this test".into()))
    }

    async fn scan(&self, _args: ScanArgs) -> Result<ScanDigest, ToolError> {
        // Target-touching: a real worker scan is cage-first + policy-confirmed
        // before it reaches here; this canned facade only proves the tool is
        // offered and dispatched to the worker, returning a bounded digest.
        self.scans.fetch_add(1, Ordering::SeqCst);
        Ok(ScanDigest {
            profile: "quick-web".into(),
            verdict: "clean".into(),
            dropped: None,
            checks_run: 1,
            matched: 0,
            requests_sent: 1,
            checks: Vec::new(),
        })
    }

    async fn oast(&self, _args: OastArgs) -> Result<OastDigest, ToolError> {
        // Non-target: a bounded poll digest, no raw packets.
        self.oasts.fetch_add(1, Ordering::SeqCst);
        Ok(OastDigest {
            action: "poll".into(),
            minted: None,
            interactions: Vec::new(),
            returned: 0,
            total: 0,
            truncated: false,
        })
    }

    async fn canary(&self, _args: CanaryArgs) -> Result<CanaryDigest, ToolError> {
        // Non-target: a bounded list digest.
        self.canaries.fetch_add(1, Ordering::SeqCst);
        Ok(CanaryDigest {
            action: "list".into(),
            created: None,
            canaries: vec![CanaryView {
                id: "cnry_demo".into(),
                label: "demo".into(),
                active: true,
            }],
            hits: Vec::new(),
            returned: 1,
            truncated: false,
        })
    }

    fn role(&self) -> Role {
        self.role
    }
}

fn context(allowed: &[&str]) -> BindContext {
    BindContext {
        allowed_tools: allowed.iter().map(|s| (*s).to_owned()).collect(),
        ..BindContext::default()
    }
}

/// The far end: an in-qube-style MCP client over the mux.
struct Peer {
    _channel: Channel,
    mcp: StreamEndpoint,
    /// Bytes received on the MCP stream, not yet a whole line.
    buf: Vec<u8>,
    /// What the bind told this Familiar.
    bound: BindContext,
}

impl Peer {
    /// Runs the client half of the bind on `stream`, then starts the mux.
    async fn bind<S>(stream: S) -> Peer
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let (mut r, mut w) = tokio::io::split(stream);
        let hello = Hello {
            proto_version: PROTO_VERSION,
            token: TOKEN.into(),
        };
        write_frame(&mut w, tag::HANDSHAKE, &serde_json::to_vec(&hello).unwrap())
            .await
            .unwrap();
        let reply = read_frame(&mut r).await.unwrap();
        assert_eq!(reply.tag, tag::HANDSHAKE);
        let BindResponse::Ok(bound) = serde_json::from_slice(&reply.payload).unwrap() else {
            panic!("bind refused");
        };
        let (channel, mut streams) = Channel::start(r, w, &MUX_TAGS);
        Peer {
            _channel: channel,
            mcp: streams.remove(&tag::MCP).unwrap(),
            buf: Vec::new(),
            bound,
        }
    }

    async fn send_raw(&self, bytes: &[u8]) {
        self.mcp.send(bytes.to_vec()).await.unwrap();
    }

    /// The next response line, whatever frames it arrived in.
    async fn line(&mut self) -> Value {
        loop {
            if let Some(pos) = self.buf.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = self.buf.drain(..=pos).collect();
                return serde_json::from_slice(&line).unwrap();
            }
            let more = tokio::time::timeout(T, self.mcp.recv())
                .await
                .expect("a response in time")
                .expect("the stream is open");
            self.buf.extend(more);
        }
    }

    async fn rpc(&mut self, request: Value) -> Value {
        let mut line = request.to_string().into_bytes();
        line.push(b'\n');
        self.send_raw(&line).await;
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

    async fn call(&mut self, name: &str, arguments: Value) -> Value {
        self.rpc(json!({
            "jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": { "name": name, "arguments": arguments },
        }))
        .await
    }
}

type Served = tokio::task::JoinHandle<Result<Vec<(String, bool)>, McpServeError>>;

/// Accepts one connection from `listener`, binds it with `allowed`, and
/// serves its MCP stream to `tools` at `tier`. Yields the calls it saw.
fn serve<L>(mut listener: L, tools: Arc<Canned>, tier: Tier, allowed: &[&str]) -> Served
where
    L: FamiliarListener + 'static,
{
    let provider = FixedBindContext::new(TOKEN, context(allowed));
    tokio::spawn(async move {
        let (r, w) = listener.accept().await.unwrap();
        let session = familiar::accept(r, w, &provider).await.unwrap();
        let mut calls = Vec::new();
        familiar::serve_mcp(
            &*tools,
            tier,
            &session.context.allowed_tools,
            session.mcp,
            |name, is_error| calls.push((name.to_owned(), is_error)),
        )
        .await?;
        Ok(calls)
    })
}

/// A served in-memory session.
async fn memory(tools: &Arc<Canned>, tier: Tier, allowed: &[&str]) -> (Peer, Served) {
    let (listener, dialer) = MemoryListener::new();
    let served = serve(listener, tools.clone(), tier, allowed);
    let peer = Peer::bind(dialer.dial().await.unwrap()).await;
    (peer, served)
}

fn unknown_tool(v: &Value, name: &str) -> bool {
    v["error"]["code"] == -32602 && v["error"]["message"] == format!("unknown tool `{name}`")
}

const HISTORY_AND_SEND: &[&str] = &["query_history", "send_request"];

#[tokio::test]
async fn a_familiar_lists_and_calls_a_read_tool_over_the_mux() {
    let tools = Canned::new(Role::Worker);
    let (mut peer, served) = memory(&tools, Tier::Send, HISTORY_AND_SEND).await;
    assert_eq!(peer.bound.allowed_tools, HISTORY_AND_SEND);

    let init = peer
        .rpc(json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {} }))
        .await;
    assert_eq!(init["result"]["serverInfo"]["name"], "hexe-apprentice");
    // A notification gets no answer; the next response is the list's.
    peer.send_raw(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n")
        .await;

    assert_eq!(peer.list().await, HISTORY_AND_SEND);

    let out = peer.call("query_history", json!({ "limit": 5 })).await;
    assert_eq!(out["result"]["isError"], false);
    let rows = &out["result"]["structuredContent"]["rows"];
    assert_eq!(rows[0]["id"], 7);
    assert_eq!(rows[0]["path"], "/cart");
    // A digest: metadata only, no request or response bytes.
    assert!(rows[0].get("request").is_none() && rows[0].get("response").is_none());
    assert_eq!(tools.touched(), 0);

    drop(peer);
    let calls = tokio::time::timeout(T, served)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(calls, [("query_history".to_owned(), false)]);
}

#[tokio::test]
async fn a_send_tool_is_reached_only_by_a_worker_at_the_send_tier() {
    // The gate open: a worker, the send tier, the tool on the allow-list.
    let tools = Canned::new(Role::Worker);
    let (mut peer, _served) = memory(&tools, Tier::Send, HISTORY_AND_SEND).await;
    let out = peer
        .call("send_request", json!({ "url": "http://in.scope.test/" }))
        .await;
    assert_eq!(out["result"]["isError"], false);
    assert_eq!(out["result"]["structuredContent"]["sent"], true);
    assert_eq!(tools.sends.load(Ordering::SeqCst), 1);

    // The read-only tier: the same bind, the same list, no send tool.
    let tools = Canned::new(Role::Worker);
    let (mut peer, served) = memory(&tools, Tier::ReadOnly, HISTORY_AND_SEND).await;
    assert_eq!(peer.list().await, ["query_history"]);
    let out = peer
        .call("send_request", json!({ "url": "http://in.scope.test/" }))
        .await;
    assert!(unknown_tool(&out, "send_request"), "{out}");
    let out = peer
        .call(
            "run_tool",
            json!({ "action": "nmap", "host": "h", "port": 1 }),
        )
        .await;
    assert!(unknown_tool(&out, "run_tool"), "{out}");
    assert_eq!(tools.touched(), 0, "nothing reached the facade");
    // The read tool still works there.
    let out = peer.call("query_history", json!({})).await;
    assert_eq!(out["result"]["isError"], false);
    drop(peer);
    let calls = tokio::time::timeout(T, served)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(
        calls,
        [
            ("send_request".to_owned(), true),
            ("run_tool".to_owned(), true),
            ("query_history".to_owned(), false),
        ]
    );
}

/// The T2-C active-engagement tools, plus a read tool to prove the mux works.
const ACTIVE_TOOLS: &[&str] = &["query_history", "oast", "canary", "scan"];

#[tokio::test]
async fn a_worker_lists_and_calls_the_active_engagement_tools_at_the_send_tier() {
    // T2-C: oast / canary / scan reach the Tier-3 worker at Tier 2, over the
    // same mux + dispatcher as every other tool.
    let tools = Canned::new(Role::Worker);
    let (mut peer, served) = memory(&tools, Tier::Send, ACTIVE_TOOLS).await;
    let mut listed = peer.list().await;
    listed.sort();
    assert_eq!(listed, ["canary", "oast", "query_history", "scan"]);

    // oast / canary touch no target; scan is target-touching but here the
    // canned facade stands in for the real cage-first + policy-confirmed path.
    let oast = peer.call("oast", json!({ "action": "poll" })).await;
    assert_eq!(oast["result"]["isError"], false, "{oast}");
    assert_eq!(oast["result"]["structuredContent"]["action"], "poll");

    let canary = peer.call("canary", json!({ "action": "list" })).await;
    assert_eq!(canary["result"]["isError"], false, "{canary}");
    assert_eq!(
        canary["result"]["structuredContent"]["canaries"][0]["id"],
        "cnry_demo"
    );

    let scan = peer.call("scan", json!({ "request_id": 1 })).await;
    assert_eq!(scan["result"]["isError"], false, "{scan}");
    assert_eq!(scan["result"]["structuredContent"]["verdict"], "clean");
    // A bounded digest: no raw request/response bytes.
    assert!(scan["result"]["structuredContent"].get("bytes").is_none());

    assert_eq!(tools.oasts.load(Ordering::SeqCst), 1);
    assert_eq!(tools.canaries.load(Ordering::SeqCst), 1);
    assert_eq!(tools.scans.load(Ordering::SeqCst), 1);

    drop(peer);
    let calls = tokio::time::timeout(T, served)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(
        calls,
        [
            ("oast".to_owned(), false),
            ("canary".to_owned(), false),
            ("scan".to_owned(), false),
        ]
    );
}

#[tokio::test]
async fn a_read_only_worker_is_offered_none_of_the_active_engagement_tools() {
    // T2-C: the active tools are a Tier-2 opt-in; a read-only worker sees none.
    let tools = Canned::new(Role::Worker);
    let (mut peer, _served) = memory(&tools, Tier::ReadOnly, ACTIVE_TOOLS).await;
    assert_eq!(peer.list().await, ["query_history"]);
    for name in ["oast", "canary", "scan"] {
        let args = if name == "scan" {
            json!({ "request_id": 1 })
        } else {
            json!({ "action": "list" })
        };
        let out = peer.call(name, args).await;
        assert!(unknown_tool(&out, name), "{name}: {out}");
    }
    assert_eq!(tools.touched(), 0, "nothing reached the facade");
    assert_eq!(tools.oasts.load(Ordering::SeqCst), 0);
    assert_eq!(tools.canaries.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_facade_that_is_not_a_workers_is_never_served() {
    for role in [Role::Mcp, Role::Main, Role::Task, Role::Planner] {
        let tools = Canned::new(role);
        let (mut peer, served) = memory(&tools, Tier::Send, HISTORY_AND_SEND).await;
        let err = tokio::time::timeout(T, served)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err();
        assert!(matches!(err, McpServeError::NotWorker(_)), "{role:?}");
        // The stream is closed without an answer.
        peer.send_raw(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}\n")
            .await;
        let end = tokio::time::timeout(T, peer.mcp.recv()).await.unwrap();
        assert!(end.is_none(), "{role:?} got an answer");
        assert_eq!(tools.touched(), 0);
    }
}

#[tokio::test]
async fn the_allow_list_narrows_and_never_widens_the_offer() {
    // The send tier, but the bind does not allow the send tool.
    let tools = Canned::new(Role::Worker);
    let (mut peer, _served) = memory(&tools, Tier::Send, &["query_history"]).await;
    assert_eq!(peer.list().await, ["query_history"]);
    let out = peer
        .call("send_request", json!({ "url": "http://in.scope.test/" }))
        .await;
    assert!(unknown_tool(&out, "send_request"), "{out}");
    assert_eq!(tools.touched(), 0);

    // A list naming tools a worker is never offered (an operator-card tool,
    // a planner tool, a memory tool) and tools HEXE does not have.
    let wide = &[
        "query_history",
        "add_note",
        "cook_recipe",
        "record_intent",
        "memory_write",
        "task_start",
        "run_nmap",
    ];
    let tools = Canned::new(Role::Worker);
    let (mut peer, _served) = memory(&tools, Tier::Send, wide).await;
    assert_eq!(peer.list().await, ["query_history"]);
    for name in &wide[1..] {
        let out = peer.call(name, json!({})).await;
        assert!(unknown_tool(&out, name), "{name}: {out}");
    }

    // An empty list permits nothing.
    let tools = Canned::new(Role::Worker);
    let (mut peer, _served) = memory(&tools, Tier::Send, &[]).await;
    assert!(peer.list().await.is_empty());
    let out = peer.call("query_history", json!({})).await;
    assert!(unknown_tool(&out, "query_history"), "{out}");
}

#[tokio::test]
async fn the_same_holds_over_the_loopback_provider() {
    let listener = LoopbackListener::bind("127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();
    let addr = listener.local_addr().unwrap();
    let tools = Canned::new(Role::Worker);
    let served = serve(listener, tools.clone(), Tier::ReadOnly, HISTORY_AND_SEND);
    let stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let mut peer = Peer::bind(stream).await;

    assert_eq!(peer.list().await, ["query_history"]);
    let out = peer.call("query_history", json!({})).await;
    assert_eq!(out["result"]["structuredContent"]["returned"], 1);
    let out = peer
        .call("send_request", json!({ "url": "http://in.scope.test/" }))
        .await;
    assert!(unknown_tool(&out, "send_request"), "{out}");
    assert_eq!(tools.touched(), 0);
    drop(peer);
    tokio::time::timeout(T, served)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn lines_are_read_across_frames_and_hostile_input_never_panics() {
    let tools = Canned::new(Role::Worker);
    let (mut peer, served) = memory(&tools, Tier::Send, HISTORY_AND_SEND).await;

    // One request split over three frames.
    let line = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n";
    peer.send_raw(&line[..5]).await;
    peer.send_raw(&line[5..20]).await;
    peer.send_raw(&line[20..]).await;
    assert_eq!(peer.line().await["id"], 1);

    // Two requests in one frame.
    peer.send_raw(
        b"{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}\n{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"ping\"}\n",
    )
    .await;
    assert_eq!(peer.line().await["id"], 2);
    assert_eq!(peer.line().await["id"], 3);

    // Not JSON, not UTF-8, a batch, a nameless call, bad arguments.
    peer.send_raw(b"{ not json\n").await;
    assert_eq!(peer.line().await["error"]["code"], -32700);
    peer.send_raw(b"\xff\xfe\x00\x01\n").await;
    assert_eq!(peer.line().await["error"]["code"], -32700);
    peer.send_raw(b"[1,2,3]\n").await;
    assert_eq!(peer.line().await["error"]["code"], -32600);
    let v = peer
        .rpc(json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {} }))
        .await;
    assert_eq!(v["error"]["code"], -32602);
    let v = peer.call("query_history", json!({ "limit": "many" })).await;
    assert_eq!(v["result"]["isError"], true);

    // A line over the protocol's 1 MiB cap, in several frames: one parse
    // error, and the stream stays aligned for the next request.
    let chunk = vec![b'a'; 512 * 1024];
    for _ in 0..3 {
        peer.send_raw(&chunk).await;
    }
    peer.send_raw(b"\n").await;
    assert_eq!(peer.line().await["error"]["code"], -32700);
    let v = peer
        .rpc(json!({ "jsonrpc": "2.0", "id": 5, "method": "ping" }))
        .await;
    assert_eq!(v["id"], 5);

    assert_eq!(tools.touched(), 0);
    drop(peer);
    tokio::time::timeout(T, served)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn a_hang_up_during_a_held_call_tells_the_facade() {
    let park = Arc::new(Notify::new());
    let tools = Arc::new(Canned {
        role: Role::Worker,
        sends: AtomicUsize::new(0),
        tool_runs: AtomicUsize::new(0),
        scans: AtomicUsize::new(0),
        oasts: AtomicUsize::new(0),
        canaries: AtomicUsize::new(0),
        gone: AtomicUsize::new(0),
        park: Some(park),
        queries: AtomicUsize::new(0),
    });
    let (peer, served) = memory(&tools, Tier::Send, HISTORY_AND_SEND).await;
    peer.send_raw(
        b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"query_history\"}}\n",
    )
    .await;
    // Once the call is in (it parks), hang up without reading the answer.
    tokio::time::timeout(T, async {
        while tools.queries.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the call never reached the facade");
    drop(peer);
    // `client_gone` releases the parked call, so the service ends.
    let _ = tokio::time::timeout(T, served).await.unwrap().unwrap();
    assert_eq!(tools.gone.load(Ordering::SeqCst), 1);
}
