//! AP1: handoffs recorded by the real engine — over the MCP socket, at Tier 2
//! through the confirm queue, persisted beside the notes.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use hexe_core::apprentice::handoff::{HandoffState, Payload, SampleResult, HARD_CAP, MAX_FILE};
use hexe_core::apprentice::HandoffKind;
use hexe_core::history::NewEntry;
use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};
use hexe_core::scope::{Scope, ScopeRule};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

use super::*;
use crate::testkit::engine::RealEngine;

const T: Duration = Duration::from_secs(2);

fn entry_to(port: u16) -> NewEntry {
    let req = format!("GET /a?id=1 HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n");
    NewEntry::new(
        ToolSource::Proxy,
        Target::new(Scheme::Http, "127.0.0.1", port),
        HttpMessage::request(req.into_bytes()),
        Some(HttpMessage::response(
            b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_vec(),
        )),
    )
}

/// A loopback listener counting every connection (any accept = a contact).
async fn sink() -> (u16, Arc<AtomicUsize>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let hits = Arc::new(AtomicUsize::new(0));
    let h = hits.clone();
    tokio::spawn(async move {
        while let Ok((s, _)) = listener.accept().await {
            h.fetch_add(1, Ordering::SeqCst);
            drop(s);
        }
    });
    (port, hits)
}

/// A loopback origin answering `200 ok` and counting requests.
async fn origin() -> (u16, Arc<AtomicUsize>) {
    use tokio::io::AsyncReadExt;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let hits = Arc::new(AtomicUsize::new(0));
    let h = hits.clone();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let h = h.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 1024];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut chunk).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(chunk.get(..n).unwrap_or_default()),
                    }
                }
                h.fetch_add(1, Ordering::SeqCst);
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

/// One MCP connection to the running server.
struct Client {
    reader: BufReader<tokio::net::tcp::OwnedReadHalf>,
    write: tokio::net::tcp::OwnedWriteHalf,
}

impl Client {
    async fn connect(addr: SocketAddr) -> Self {
        let (read, write) = TcpStream::connect(addr).await.unwrap().into_split();
        Self {
            reader: BufReader::new(read),
            write,
        }
    }

    async fn rpc(&mut self, line: &str) -> serde_json::Value {
        self.write.write_all(line.as_bytes()).await.unwrap();
        self.write.write_all(b"\n").await.unwrap();
        let mut buf = String::new();
        self.reader.read_line(&mut buf).await.unwrap();
        serde_json::from_str(&buf).unwrap()
    }

    async fn call(&mut self, id: u32, name: &str, args: serde_json::Value) -> serde_json::Value {
        let line = serde_json::json!({
            "jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": { "name": name, "arguments": args },
        });
        self.rpc(&line.to_string()).await
    }
}

fn project_dir(handle: &EngineHandle) -> PathBuf {
    handle.scope_path().unwrap().parent().unwrap().to_path_buf()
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

fn only(handle: &EngineHandle, kind: HandoffKind) -> Vec<Arc<hexe_core::apprentice::Handoff>> {
    handle
        .apprentice()
        .snapshot()
        .handoffs
        .iter()
        .filter(|h| h.kind() == kind)
        .cloned()
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cook_recipe_over_mcp_is_a_recipe_handoff_with_the_engines_sample() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let addr = handle
        .apprentice()
        .start(Some("127.0.0.1:0".parse().unwrap()))
        .unwrap();
    let mut c = Client::connect(addr).await;
    let v = c
        .call(
            1,
            "cook_recipe",
            serde_json::json!({ "name": "url2", "steps": [{ "op": "url-encode" }, { "op": "url-encode" }] }),
        )
        .await;
    assert_eq!(v["result"]["isError"], false);
    let share = v["result"]["structuredContent"]["share"]
        .as_str()
        .unwrap()
        .to_owned();

    let snap = handle.apprentice().snapshot();
    assert_eq!(snap.handoffs.len(), 1);
    assert_eq!(snap.needs_me, 1);
    assert_eq!(snap.unread(), 1);
    let h = &snap.handoffs[0];
    assert_eq!(h.state, HandoffState::New);
    assert!(h.asked.is_none());
    assert_eq!(h.did[0].tool, "cook_recipe");
    let Payload::Recipe(card) = &h.payload else {
        panic!("recipe")
    };
    assert_eq!(card.name, "url2");
    assert_eq!(card.steps.len(), 2);
    assert_eq!(card.share, share);
    assert_eq!(
        card.result,
        SampleResult::Ok {
            text: "%253Cscript%253E".into(),
            truncated: false
        }
    );
    handle.apprentice().stop();
    rig.shutdown(T).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn refused_calls_over_mcp_are_refusals_with_unchanged_replies() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let addr = handle
        .apprentice()
        .start(Some("127.0.0.1:0".parse().unwrap()))
        .unwrap();
    let mut c = Client::connect(addr).await;
    let v = c
        .call(
            1,
            "cook_recipe",
            serde_json::json!({ "steps": [{ "op": "url-encode" }, { "op": "url-encode" }, { "op": "no-such-encode" }] }),
        )
        .await;
    // The JSON-RPC result is what it was before AP1.
    assert_eq!(
        v["result"],
        serde_json::json!({
            "content": [{ "type": "text", "text": "invalid arguments: step 3 has unknown operation `no-such-encode`" }],
            "structuredContent": { "error": "invalid arguments: step 3 has unknown operation `no-such-encode`" },
            "isError": true,
        })
    );
    let v = c
        .call(2, "send_request", serde_json::json!({ "url": "http://x/" }))
        .await;
    assert_eq!(
        v["error"]["code"], -32602,
        "a Tier-2 tool at Tier 1 is still unknown"
    );
    let v = c
        .rpc(r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{}}"#)
        .await;
    assert_eq!(v["error"]["code"], -32602);

    let refusals = only(&handle, HandoffKind::Refusal);
    assert_eq!(refusals.len(), 3);
    let whats: Vec<String> = refusals
        .iter()
        .map(|h| match &h.payload {
            Payload::Refusal(r) => r.what.clone(),
            _ => unreachable!(),
        })
        .collect();
    assert_eq!(whats[0], "No operation named no-such-encode");
    assert_eq!(
        whats[1],
        "send_request is a Tier 2 tool · the Apprentice runs at Tier 1"
    );
    assert_eq!(whats[2], "A tool call without a tool name");
    let Payload::Refusal(r) = &refusals[0].payload else {
        unreachable!()
    };
    let instead = r.instead.as_deref().unwrap();
    assert!(instead.starts_with("HEXE has base64-encode"), "{instead}");
    assert_eq!(
        handle.apprentice().snapshot().needs_me,
        0,
        "refusals never need me"
    );
    handle.apprentice().stop();
    rig.shutdown(T).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tier1_handoffs_touch_the_target_zero_times() {
    let (port, hits) = sink().await;
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    handle
        .history()
        .unwrap()
        .insert(vec![entry_to(port)])
        .await
        .unwrap();
    let addr = handle
        .apprentice()
        .start(Some("127.0.0.1:0".parse().unwrap()))
        .unwrap();
    let mut c = Client::connect(addr).await;
    c.call(
        1,
        "cook_recipe",
        serde_json::json!({ "steps": [{ "op": "url-encode" }] }),
    )
    .await;
    c.call(
        2,
        "add_note",
        serde_json::json!({ "node": format!("host:127.0.0.1:{port}"), "body": "b" }),
    )
    .await;
    c.call(
        3,
        "list_insertion_points",
        serde_json::json!({ "request_id": 1 }),
    )
    .await;
    c.call(4, "nope", serde_json::json!({})).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        hits.load(Ordering::SeqCst),
        0,
        "no handoff reached the target"
    );
    let kinds: Vec<HandoffKind> = handle
        .apprentice()
        .snapshot()
        .handoffs
        .iter()
        .map(|h| h.kind())
        .collect();
    assert_eq!(
        kinds,
        [HandoffKind::Recipe, HandoffKind::Note, HandoffKind::Refusal]
    );
    assert!(apprentice::exposes_no_target_tool());
    handle.apprentice().stop();
    rig.shutdown(T).await;
}

async fn tier2(handle: &EngineHandle) -> Arc<EngineApprenticeTools> {
    handle
        .scope()
        .set(Scope::new().include(ScopeRule::host("127.0.0.1").unwrap()));
    handle
        .apprentice()
        .start_tier(Some("127.0.0.1:0".parse().unwrap()), Tier::Send)
        .unwrap();
    Arc::new(handle.apprentice().build_tools().unwrap())
}

fn post(
    tools: &Arc<EngineApprenticeTools>,
    port: u16,
) -> JoinHandle<Result<SendOutcome, ToolError>> {
    let t = tools.clone();
    tokio::spawn(async move {
        t.send_request(SendRequestArgs {
            url: format!("http://127.0.0.1:{port}/cart"),
            method: Some("POST".into()),
            headers: Vec::new(),
            body: Some("qty=-3".into()),
            body_base64: None,
        })
        .await
    })
}

async fn pending_send(handle: &EngineHandle) -> Arc<hexe_core::apprentice::Handoff> {
    let mut found = None;
    wait_for(|| {
        found = only(handle, HandoffKind::Send)
            .into_iter()
            .find(|h| h.state == HandoffState::Pending);
        found.is_some()
    })
    .await;
    found.unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_held_send_is_a_pending_handoff_then_follows_the_queue() {
    let (port, hits) = origin().await;
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let tools = tier2(&handle).await;

    // Denied by the operator.
    let jh = post(&tools, port);
    let h = pending_send(&handle).await;
    let Payload::Send(s) = &h.payload else {
        panic!()
    };
    assert_eq!(s.method, "POST");
    assert_eq!(s.url, format!("http://127.0.0.1:{port}/cart"));
    assert!(s.mutating);
    assert_eq!(handle.apprentice().snapshot().needs_me, 1);
    assert_eq!(
        handle.apprentice().delete_handoff(h.id),
        Err(DeleteError::Pending),
        "a pending send cannot be deleted"
    );
    assert!(handle.apprentice().deny_handoff(h.id, DenyReason::User));
    assert!(!jh.await.unwrap().unwrap().sent);
    assert_eq!(
        handle.apprentice().handoff(h.id).unwrap().state,
        HandoffState::Denied(DenyReason::User)
    );
    assert!(!handle.apprentice().approve_handoff(h.id), "decided once");

    // Approved: approved → sent, with the status and the row.
    let jh = post(&tools, port);
    let h = pending_send(&handle).await;
    assert!(handle.apprentice().approve_handoff(h.id));
    let out = jh.await.unwrap().unwrap();
    assert!(out.sent);
    let done = handle.apprentice().handoff(h.id).unwrap();
    assert_eq!(done.state, HandoffState::Sent);
    let Payload::Send(s) = &done.payload else {
        panic!()
    };
    assert_eq!(s.result.unwrap().status, Some(200));
    assert_eq!(s.result.unwrap().history_id, out.history_id);
    assert_eq!(hits.load(Ordering::SeqCst), 1, "only the approved one sent");

    // Hiding the window (AP2) denies every pending one.
    let jh = post(&tools, port);
    let h = pending_send(&handle).await;
    assert_eq!(
        handle
            .apprentice()
            .deny_all_pending(DenyReason::WindowHidden),
        1
    );
    assert!(!jh.await.unwrap().unwrap().sent);
    assert_eq!(
        handle.apprentice().handoff(h.id).unwrap().state,
        HandoffState::Denied(DenyReason::WindowHidden)
    );

    // Halt (server stop) denies.
    let jh = post(&tools, port);
    let h = pending_send(&handle).await;
    handle.apprentice().stop();
    assert!(!jh.await.unwrap().unwrap().sent);
    assert_eq!(
        handle.apprentice().handoff(h.id).unwrap().state,
        HandoffState::Denied(DenyReason::Halted)
    );
    assert_eq!(
        hits.load(Ordering::SeqCst),
        1,
        "no denied send left the box"
    );
    rig.shutdown(T).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_full_queue_denies_the_oldest_pending_handoff() {
    let (port, hits) = origin().await;
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let tools = tier2(&handle).await;
    let first = post(&tools, port);
    let oldest = pending_send(&handle).await;
    let mut rest = Vec::new();
    for _ in 0..MAX_PENDING_CONFIRMS {
        rest.push(post(&tools, port));
    }
    assert!(!first.await.unwrap().unwrap().sent, "evicted = denied");
    assert_eq!(
        handle.apprentice().handoff(oldest.id).unwrap().state,
        HandoffState::Denied(DenyReason::QueueFull)
    );
    wait_for(|| handle.apprentice().snapshot().pending.len() == MAX_PENDING_CONFIRMS).await;
    handle.apprentice().stop();
    for jh in rest {
        assert!(!jh.await.unwrap().unwrap().sent);
    }
    assert_eq!(hits.load(Ordering::SeqCst), 0);
    rig.shutdown(T).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn shutdown_denies_and_persists_and_a_saved_pending_loads_expired() {
    let (port, hits) = origin().await;
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let path = project_dir(&handle).join("apprentice").join(HANDOFFS_FILE);
    let tools = tier2(&handle).await;
    let jh = post(&tools, port);
    let h = pending_send(&handle).await;
    let RealEngine { engine, dir, .. } = rig;
    engine.shutdown(T).await;
    assert!(!jh.await.unwrap().unwrap().sent);
    drop(tools);

    let text = std::fs::read_to_string(&path).expect("handoffs.jsonl written on shutdown");
    assert!(text.contains("app_closed"), "{text}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "handoffs file is owner-only");
    }
    assert!(!text.contains("qty=-3"), "no request body is ever written");

    // A record saved as pending (the process died before it could record)
    // loads as expired, never re-enters the queue, and the queue's ids move on.
    let pending_line = text.replace(
        "{\"state\":\"denied\",\"reason\":\"app_closed\"",
        "{\"state\":\"pending\"",
    );
    let pending_line = pending_line.replace(
        "\"state\":\"denied\",\"reason\":\"app_closed\"",
        "\"state\":\"pending\"",
    );
    std::fs::write(&path, pending_line).unwrap();
    let notes = path.with_file_name("notes.jsonl");
    let slot = ApprenticeSlot::new(Some(notes), SendPolicy::default());
    let back = slot.handoffs.get(h.id).unwrap();
    assert_eq!(back.state, HandoffState::Expired);
    assert!(slot.confirms.confirm_for(h.id).is_none());
    let (next, _, _, _) = slot
        .confirms
        .enqueue("POST", "u", b"POST / HTTP/1.1\r\n\r\n", |c| {
            hexe_core::apprentice::HandoffDraft::new(
                Payload::Send(hexe_core::apprentice::handoff::SendPayload {
                    method: "POST".into(),
                    url: "u".into(),
                    mutating: true,
                    cage: CageNote::InScope,
                    confirm_id: c,
                    result: None,
                }),
                "send_request",
                true,
                "",
            )
        });
    assert!(
        next > h.confirm_id().unwrap(),
        "an old id never names a new request"
    );
    assert_eq!(hits.load(Ordering::SeqCst), 0);
    drop(dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn handoffs_persist_beside_the_notes_and_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let notes = dir.path().join("apprentice").join("notes.jsonl");
    let slot = ApprenticeSlot::new(Some(notes.clone()), SendPolicy::default());
    let note = slot.notes.add("host:a", None, "NOTE-BODY");
    slot.handoffs
        .record(hexe_core::apprentice::HandoffDraft::new(
            Payload::Note { note_id: note.id },
            "add_note",
            true,
            "",
        ));
    let share = hexe_core::recipe::share::encode_recipe(&{
        let mut r = hexe_core::recipe::Recipe::new("r");
        r.operations
            .push(hexe_core::recipe::RecipeOp::new("hex-encode"));
        r
    });
    let card = handoffs::recipe_card(&share).unwrap();
    slot.handoffs
        .record(hexe_core::apprentice::HandoffDraft::new(
            Payload::Recipe(card),
            "cook_recipe",
            true,
            "",
        ));
    slot.persist_notes();
    let path = dir.path().join("apprentice").join(HANDOFFS_FILE);
    wait_for(|| std::fs::read_to_string(&path).is_ok_and(|t| t.lines().count() == 2)).await;
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        !text.contains("NOTE-BODY"),
        "a note handoff references, never copies"
    );
    assert!(text.contains("\"source\":\"apprentice\""), "attributed");
    wait_for(|| notes.exists()).await;

    let back = ApprenticeSlot::new(Some(notes.clone()), SendPolicy::default());
    let a: Vec<_> = slot
        .handoffs
        .snapshot()
        .iter()
        .map(|h| (**h).clone())
        .collect();
    let b: Vec<_> = back
        .handoffs
        .snapshot()
        .iter()
        .map(|h| (**h).clone())
        .collect();
    assert_eq!(a, b);

    // A note deleted while HEXE was closed drops its handoff on load.
    std::fs::write(&notes, "").unwrap();
    let pruned = ApprenticeSlot::new(Some(notes), SendPolicy::default());
    let kinds: Vec<_> = pruned
        .handoffs
        .snapshot()
        .iter()
        .map(|h| h.kind())
        .collect();
    assert_eq!(kinds, [HandoffKind::Recipe]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hostile_handoffs_file_never_panics() {
    let dir = tempfile::tempdir().unwrap();
    let ap = dir.path().join("apprentice");
    std::fs::create_dir_all(&ap).unwrap();
    let path = ap.join(HANDOFFS_FILE);
    let notes = ap.join("notes.jsonl");
    // Garbage, a huge line and a truncated object.
    let mut junk = b"\xff\xfe{{{\n".to_vec();
    junk.extend(std::iter::repeat_n(b'a', 200_000));
    junk.extend_from_slice(b"\n{\"id\":1,\"source\":\"appr");
    std::fs::write(&path, &junk).unwrap();
    let slot = ApprenticeSlot::new(Some(notes.clone()), SendPolicy::default());
    assert!(slot.handoffs.snapshot().is_empty());
    assert_eq!(slot.handoff_load.skipped, 3);

    // An oversized file is refused before allocation and set aside, not lost.
    let f = std::fs::File::create(&path).unwrap();
    f.set_len(MAX_FILE + 1).unwrap();
    drop(f);
    let slot = ApprenticeSlot::new(Some(notes), SendPolicy::default());
    assert!(slot.handoffs.snapshot().is_empty());
    assert!(!path.exists(), "set aside");
    assert!(ap.join("handoffs.jsonl.bad").exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_file_that_cannot_be_set_aside_is_never_overwritten() {
    // QA-1603: when every `.bad` name was taken the next coalesced write
    // replaced the refused file (the only copy of the old handoffs).
    let dir = tempfile::tempdir().unwrap();
    let ap = dir.path().join("apprentice");
    std::fs::create_dir_all(&ap).unwrap();
    let path = ap.join(HANDOFFS_FILE);
    std::fs::write(ap.join("handoffs.jsonl.bad"), "").unwrap();
    for n in 1..100 {
        std::fs::write(ap.join(format!("handoffs.jsonl.bad.{n}")), "").unwrap();
    }
    let f = std::fs::File::create(&path).unwrap();
    f.set_len(MAX_FILE + 1).unwrap();
    drop(f);
    let slot = ApprenticeSlot::new(Some(ap.join("notes.jsonl")), SendPolicy::default());
    assert!(
        slot.persister.is_none(),
        "this session keeps them in memory"
    );
    slot.handoffs
        .record(hexe_core::apprentice::HandoffDraft::refusal(
            handoffs::tool_refusal("t", "refused", None),
        ));
    slot.flush_handoffs().await;
    assert_eq!(std::fs::metadata(&path).unwrap().len(), MAX_FILE + 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn note_handoff_and_note_stay_one() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let tools = handle.apprentice().build_tools().unwrap();
    hexe_core::apprentice::tools::call_tool(
        &tools,
        Tier::ReadOnly,
        "add_note",
        serde_json::json!({ "node": "host:a", "body": "b" }),
    )
    .await
    .unwrap();
    let h = only(&handle, HandoffKind::Note).remove(0);
    let Payload::Note { note_id } = h.payload else {
        panic!()
    };
    assert!(handle.apprentice().accept_handoff(h.id));
    assert_eq!(
        handle.apprentice().handoff(h.id).unwrap().state,
        HandoffState::Accepted
    );
    assert_eq!(
        handle.apprentice().snapshot().notes[0].status,
        NoteStatus::Accepted
    );
    // The existing note path moves the handoff too.
    assert!(handle.apprentice().discard_note(note_id));
    assert_eq!(
        handle.apprentice().handoff(h.id).unwrap().state,
        HandoffState::Discarded
    );
    // Deleting the handoff deletes the note.
    handle.apprentice().delete_handoff(h.id).unwrap();
    assert!(handle.apprentice().snapshot().notes.is_empty());
    assert!(handle.apprentice().handoff(h.id).is_none());
    rig.shutdown(T).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn import_writes_the_library_file_and_marks_the_handoff() {
    let lib = tempfile::tempdir().unwrap();
    let recipes = lib.path().join("recipes");
    let r2 = recipes.clone();
    let rig = RealEngine::start_with(crate::engine::notice::UI_CHANNEL_CAPACITY, move |o| {
        o.recipes_dir = Some(r2);
    })
    .await;
    let handle = rig.engine.handle();
    let tools = handle.apprentice().build_tools().unwrap();
    for _ in 0..2 {
        hexe_core::apprentice::tools::call_tool(
            &tools,
            Tier::ReadOnly,
            "cook_recipe",
            serde_json::json!({ "name": "url2-base64", "steps": [{ "op": "url-encode" }, { "op": "base64-encode" }] }),
        )
        .await
        .unwrap();
    }
    let ids: Vec<u64> = only(&handle, HandoffKind::Recipe)
        .iter()
        .map(|h| h.id)
        .collect();
    let plan = handle
        .apprentice()
        .plan_recipe_import(ids[0])
        .await
        .unwrap();
    assert_eq!(plan.file_name, "url2-base64.toml");
    let written = handle
        .apprentice()
        .import_recipe(ids[0], plan.file_name.clone())
        .await
        .unwrap();
    assert_eq!(written, "url2-base64.toml");
    let h = handle.apprentice().handoff(ids[0]).unwrap();
    assert_eq!(h.state, HandoffState::Imported);
    let (loaded, _) = hexe_core::recipe::load(&recipes.join(&written)).unwrap();
    assert_eq!(loaded.operations.len(), 2);
    // Imported is final: a second import of the same handoff is refused.
    assert!(handle
        .apprentice()
        .plan_recipe_import(ids[0])
        .await
        .is_err());
    // The second recipe collides and gets the next free name.
    let plan = handle
        .apprentice()
        .plan_recipe_import(ids[1])
        .await
        .unwrap();
    assert!(plan.taken);
    assert_eq!(plan.file_name, "url2-base64-2.toml");
    // A path the plan did not produce is refused (the client never picks one).
    assert!(handle
        .apprentice()
        .import_recipe(ids[1], "../../evil.toml".into())
        .await
        .is_err());
    rig.shutdown(T).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_imports_of_one_handoff_write_one_file() {
    // QA-1607: a double press (or two plans → `x.toml` and `x-2.toml`) wrote
    // twice; the second import now reports the first one's file.
    let lib = tempfile::tempdir().unwrap();
    let recipes = lib.path().join("recipes");
    let r2 = recipes.clone();
    let rig = RealEngine::start_with(crate::engine::notice::UI_CHANNEL_CAPACITY, move |o| {
        o.recipes_dir = Some(r2);
    })
    .await;
    let handle = rig.engine.handle();
    let tools = handle.apprentice().build_tools().unwrap();
    hexe_core::apprentice::tools::call_tool(
        &tools,
        Tier::ReadOnly,
        "cook_recipe",
        serde_json::json!({ "name": "twice", "steps": [{ "op": "url-encode" }] }),
    )
    .await
    .unwrap();
    let id = only(&handle, HandoffKind::Recipe)[0].id;
    let a = handle.apprentice().import_recipe(id, "twice.toml".into());
    let b = handle.apprentice().import_recipe(id, "twice-2.toml".into());
    let (a, b) = tokio::join!(tokio::spawn(a), tokio::spawn(b));
    let (a, b) = (a.unwrap().unwrap(), b.unwrap().unwrap());
    assert_eq!(a, b, "both report the one file written");
    let files: Vec<String> = std::fs::read_dir(&recipes)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(files, vec![a.clone()], "exactly one file");
    // A later import of the same handoff writes nothing and says which file.
    let again = handle
        .apprentice()
        .import_recipe(id, "twice-3.toml".into())
        .await
        .unwrap();
    assert_eq!(again, a);
    assert_eq!(std::fs::read_dir(&recipes).unwrap().count(), 1);
    let Payload::Recipe(card) = &handle.apprentice().handoff(id).unwrap().payload else {
        panic!()
    };
    assert_eq!(card.imported_as.as_deref(), Some(a.as_str()));
    rig.shutdown(T).await;
}

/// A loopback origin that answers only once `release` is notified.
async fn held_origin() -> (u16, Arc<tokio::sync::Notify>) {
    use tokio::io::AsyncReadExt;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let release = Arc::new(tokio::sync::Notify::new());
    let r = release.clone();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let r = r.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 1024];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut chunk).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(chunk.get(..n).unwrap_or_default()),
                    }
                }
                r.notified().await;
                let _ = s
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    )
                    .await;
            });
        }
    });
    (port, release)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_approved_send_in_flight_cannot_be_deleted() {
    // The approved card used to be deletable mid-send, losing its result.
    let (port, release) = held_origin().await;
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let tools = tier2(&handle).await;
    let jh = post(&tools, port);
    let h = pending_send(&handle).await;
    assert!(handle.apprentice().approve_handoff(h.id));
    assert_eq!(
        handle.apprentice().handoff(h.id).unwrap().state,
        HandoffState::Approved
    );
    assert_eq!(
        handle.apprentice().delete_handoff(h.id),
        Err(DeleteError::InFlight)
    );
    handle.apprentice().delete_finished_handoffs();
    assert!(
        handle.apprentice().handoff(h.id).is_some(),
        "Delete finished skips an in-flight send"
    );
    release.notify_one();
    assert!(jh.await.unwrap().unwrap().sent);
    assert_eq!(
        handle.apprentice().handoff(h.id).unwrap().state,
        HandoffState::Sent,
        "the result reached its card"
    );
    handle.apprentice().delete_handoff(h.id).unwrap();
    assert!(handle.apprentice().handoff(h.id).is_none());
    rig.shutdown(T).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cage_drop_is_a_refusal_and_a_cage_view_row() {
    let (port, hits) = sink().await;
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    handle
        .scope()
        .set(Scope::new().include(ScopeRule::host("in-scope.test").unwrap()));
    handle
        .apprentice()
        .start_tier(Some("127.0.0.1:0".parse().unwrap()), Tier::Send)
        .unwrap();
    let tools = handle.apprentice().build_tools().unwrap();
    let out = hexe_core::apprentice::tools::call_tool(
        &tools,
        Tier::Send,
        "send_request",
        serde_json::json!({ "url": format!("http://127.0.0.1:{port}/x"), "method": "POST" }),
    )
    .await
    .unwrap();
    assert!(!out.is_error);
    assert_eq!(out.structured["sent"], false);
    let refusals = only(&handle, HandoffKind::Refusal);
    assert_eq!(refusals.len(), 1);
    let Payload::Refusal(r) = &refusals[0].payload else {
        panic!()
    };
    assert_eq!(
        r.what,
        format!("cage dropped POST http://127.0.0.1:{port}/x")
    );
    assert!(
        only(&handle, HandoffKind::Send).is_empty(),
        "one call, one handoff"
    );
    let snap = handle.apprentice().snapshot();
    assert_eq!(snap.cage_dropped, 1);
    assert_eq!(snap.cage_drops.len(), 1);
    assert_eq!(hits.load(Ordering::SeqCst), 0);
    rig.shutdown(T).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn run_check_records_a_check_handoff_when_checks_are_not_held() {
    let (port, _hits) = origin().await;
    // QA-2351: checks are held by default; this one runs with
    // confirm_checks = false (a GET under confirm = mutations).
    let rig = RealEngine::start_with(crate::engine::notice::UI_CHANNEL_CAPACITY, |o| {
        o.apprentice = SendPolicy::default().with_confirm_checks(false);
    })
    .await;
    let handle = rig.engine.handle();
    handle
        .history()
        .unwrap()
        .insert(vec![entry_to(port)])
        .await
        .unwrap();
    let tools = tier2(&handle).await;
    // Wait for the background check registry.
    wait_for(|| {
        tools
            .tier2
            .as_ref()
            .is_some_and(|t| t.checks.get().get("reflected-input").is_some())
    })
    .await;
    // A GET template is not held with confirm_checks = false.
    let out = tools
        .run_check(RunCheckArgs {
            request_id: 1,
            check_id: "reflected-input".into(),
            point: Some("id".into()),
            params: Default::default(),
        })
        .await
        .unwrap();
    assert!(out.requests_sent >= 1, "{out:?}");
    let checks = only(&handle, HandoffKind::Check);
    assert_eq!(checks.len(), 1);
    assert_eq!(checks[0].state, HandoffState::Ran);
    let Payload::Check(c) = &checks[0].payload else {
        panic!()
    };
    assert_eq!(c.check_id, "reflected-input");
    assert_eq!(c.point, "id");
    assert_eq!(c.confirm_id, None, "not held");
    assert_eq!(c.result.as_ref().unwrap().requests_sent, out.requests_sent);
    rig.shutdown(T).await;
}

#[test]
fn the_snapshot_is_bounded_and_cheap() {
    let slot = ApprenticeSlot::default();
    for i in 0..(HARD_CAP + 50) {
        slot.handoffs
            .record(hexe_core::apprentice::HandoffDraft::refusal(
                handoffs::tool_refusal(&format!("t{i}"), "x", None),
            ));
    }
    let a = slot.handoffs.snapshot();
    let b = slot.handoffs.snapshot();
    assert!(a.len() <= HARD_CAP);
    assert!(Arc::ptr_eq(&a, &b), "a clone is an Arc clone");
}

// ---------------------------------------------------------------------------
// AP6 step 5: `asked` stamping and the shared activity line
// ---------------------------------------------------------------------------

fn driver_asked(exchange: u64) -> handoffs::Asked {
    handoffs::Asked {
        prompt: Some("encode it twice".into()),
        about: Some("request:1".into()),
        exchange: Some(exchange),
        thread: None,
        step: None,
    }
}

/// A facade built for the driver stamps what was asked on every handoff it
/// records (a recipe, a refusal from `call_tool`, a cage drop at Tier 2); an
/// MCP facade built beside it at the same time stamps nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_the_drivers_facade_stamps_asked() {
    let (sink_port, hits) = sink().await;
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    handle
        .scope()
        .set(Scope::new().include(ScopeRule::host("in-scope.test").unwrap()));
    handle
        .apprentice()
        .start_tier(Some("127.0.0.1:0".parse().unwrap()), Tier::Send)
        .unwrap();
    let driver = handle
        .apprentice()
        .build_tools()
        .unwrap()
        .with_asked(driver_asked(7));
    let mcp = handle.apprentice().build_tools().unwrap();
    assert_eq!(driver.asked(), Some(driver_asked(7)));
    assert_eq!(mcp.asked(), None);

    let tier = Tier::Send;
    let recipe = serde_json::json!({ "name": "x", "steps": [{ "op": "url-encode" }] });
    apprentice::tools::call_tool(&driver, tier, "cook_recipe", recipe.clone())
        .await
        .unwrap();
    apprentice::tools::call_tool(&mcp, tier, "cook_recipe", recipe)
        .await
        .unwrap();
    let _ = apprentice::tools::call_tool(&driver, tier, "set_tier", serde_json::json!({})).await;
    let url = format!("http://127.0.0.1:{sink_port}/x");
    apprentice::tools::call_tool(
        &driver,
        tier,
        "send_request",
        serde_json::json!({ "url": url }),
    )
    .await
    .unwrap();

    let snap = handle.apprentice().snapshot();
    let stamped: Vec<_> = snap.handoffs.iter().filter(|h| h.asked.is_some()).collect();
    let bare: Vec<_> = snap.handoffs.iter().filter(|h| h.asked.is_none()).collect();
    assert_eq!(stamped.len(), 3, "recipe, unknown tool, cage drop");
    assert!(stamped.iter().all(|h| h.asked == Some(driver_asked(7))));
    assert_eq!(bare.len(), 1, "the MCP facade's recipe");
    assert_eq!(bare[0].kind(), HandoffKind::Recipe);
    assert_eq!(hits.load(Ordering::SeqCst), 0);
    handle.apprentice().stop();
    rig.shutdown(T).await;
}

/// A held send's Send card carries the driver's `asked` too (the confirm
/// queue records the facade's own draft), and `Stopped` reads as such.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_held_send_from_the_driver_is_stamped() {
    let (port, hits) = origin().await;
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    handle
        .scope()
        .set(Scope::new().include(ScopeRule::host("127.0.0.1").unwrap()));
    handle
        .apprentice()
        .start_tier(Some("127.0.0.1:0".parse().unwrap()), Tier::Send)
        .unwrap();
    let driver = Arc::new(
        handle
            .apprentice()
            .build_tools()
            .unwrap()
            .with_asked(driver_asked(3)),
    );
    let d = driver.clone();
    let url = format!("http://127.0.0.1:{port}/cart");
    let jh = tokio::spawn(async move {
        apprentice::tools::call_tool(
            &*d,
            Tier::Send,
            "send_request",
            serde_json::json!({ "url": url, "method": "POST" }),
        )
        .await
    });
    let h = handle.clone();
    wait_for(|| !h.apprentice().snapshot().pending.is_empty()).await;
    let send = only(&handle, HandoffKind::Send);
    assert_eq!(send.len(), 1);
    assert_eq!(send[0].asked, Some(driver_asked(3)));
    assert!(handle
        .apprentice()
        .deny_handoff(send[0].id, DenyReason::Stopped));
    jh.await.unwrap().unwrap();
    assert_eq!(
        only(&handle, HandoffKind::Send)[0].state,
        HandoffState::Denied(DenyReason::Stopped)
    );
    assert_eq!(DenyReason::Stopped.label(), "denied · answer stopped");
    assert_eq!(hits.load(Ordering::SeqCst), 0);
    handle.apprentice().stop();
    rig.shutdown(T).await;
}

/// An MCP client's unknown tool gets its activity line (`tool error`), the
/// line the shared `record_call` writes for the driver too; a hostile name
/// is shown escaped.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_unknown_tool_over_mcp_gets_an_activity_line() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let addr = handle
        .apprentice()
        .start(Some("127.0.0.1:0".parse().unwrap()))
        .unwrap();
    let mut c = Client::connect(addr).await;
    let v = c.call(1, "approve_send", serde_json::json!({})).await;
    assert!(v["error"].is_object());
    let v = c.call(2, "evil\u{1b}[31m", serde_json::json!({})).await;
    assert!(v["error"].is_object());
    let h = handle.clone();
    wait_for(|| h.apprentice().snapshot().activity.len() >= 4).await;
    let snap = handle.apprentice().snapshot();
    let line = snap
        .activity
        .iter()
        .find(|a| a.kind == "approve_send")
        .unwrap();
    assert_eq!(line.detail, TOOL_ERROR);
    assert!(line.is_error);
    assert!(snap
        .activity
        .iter()
        .any(|a| a.kind == "evil\\u{1b}\\u{5b}31m"));
    assert!(
        snap.activity.iter().all(|a| !a.kind.contains('\u{1b}')),
        "a client's name is shown escaped"
    );
    handle.apprentice().stop();
    rig.shutdown(T).await;
}

/// CRASHFILES-10: `notes.jsonl` comes with the project and is read while
/// the engine starts. A FIFO in its place must be refused, not waited on:
/// HEXE never came up (a link to an endless device filled the memory).
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_notes_file_that_is_a_fifo_does_not_stop_the_start() {
    let dir = tempfile::tempdir().unwrap();
    let ap = dir.path().join("apprentice");
    std::fs::create_dir_all(&ap).unwrap();
    let notes = ap.join("notes.jsonl");
    let made = std::process::Command::new("mkfifo")
        .arg(&notes)
        .status()
        .is_ok_and(|s| s.success());
    if !made {
        return; // no mkfifo here
    }
    let path = notes.clone();
    let mut start = tokio::task::spawn_blocking(move || {
        drop(ApprenticeSlot::new(Some(path), SendPolicy::default()));
    });
    let started = tokio::time::timeout(Duration::from_secs(5), &mut start).await;
    if started.is_err() {
        // Let the blocked reader go, or the test would never end.
        drop(std::fs::OpenOptions::new().write(true).open(&notes));
        let _ = start.await;
    }
    assert!(started.is_ok(), "the start waits for the FIFO");
}
