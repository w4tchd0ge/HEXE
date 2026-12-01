//! Cross-cutting Apprentice tests: the quarantined-notes flow through the tool
//! dispatch, and the Tier-1 no-send invariant at the dispatch level.

use serde_json::{json, Value};

use super::test_support::MockTools;
use super::tier::Tier;
use super::tools;
use super::NoteStatus;

async fn call(tools: &MockTools, name: &str, args: Value) -> super::tools::CallOutput {
    tools::call_tool(tools, Tier::ReadOnly, name, args)
        .await
        .expect("known tool")
}

#[tokio::test]
async fn add_note_is_quarantined_and_apprentice_attributed() {
    let t = MockTools::default();
    let out = call(
        &t,
        "add_note",
        json!({ "node": "host:shop.example", "body": "login uses a JWT cookie" }),
    )
    .await;
    assert!(!out.is_error);
    assert_eq!(out.structured["source"], "apprentice");
    assert_eq!(out.structured["status"], "quarantined");
    // It landed in the quarantined layer, distinct from any operator note.
    let notes = t.notes.list();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].status, NoteStatus::Quarantined);
    assert_eq!(notes[0].source, super::NoteSource::Apprentice);
    assert_eq!(t.notes.quarantined_count(), 1);
}

#[tokio::test]
async fn bounded_digests_respect_the_limit_cap() {
    let t = MockTools::default();
    // A limit over the cap is clamped by the facade; the result stays bounded.
    let out = call(&t, "query_history", json!({ "limit": 9999 })).await;
    assert!(!out.is_error);
    let returned = out.structured["returned"].as_u64().unwrap();
    assert!(returned <= u64::from(tools::MAX_HISTORY_LIMIT));
}

#[tokio::test]
async fn get_entity_returns_neighbours() {
    let t = MockTools::default();
    let out = call(&t, "get_entity", json!({ "node": "host:shop.example" })).await;
    assert!(!out.is_error);
    assert!(!out.structured["neighbors"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn no_send_or_run_tool_can_be_called() {
    let t = MockTools::default();
    for forbidden in tools::FORBIDDEN_TOOL_NAMES {
        assert_eq!(
            tools::call_tool(&t, Tier::ReadOnly, forbidden, json!({})).await,
            Err(tools::Unknown),
            "{forbidden} must be unreachable at Tier 1"
        );
    }
    assert!(tools::exposes_no_target_tool());
}

// ---------------------------------------------------------------------------
// QA-1320..1339: adversarial Tier-1 security hardening.
// ---------------------------------------------------------------------------

use super::protocol::{serve_connection, MAX_LINE};

/// Drives one full connection over an in-memory pipe and returns the writer's
/// bytes as UTF-8. Never panics on content.
async fn serve(tools: &MockTools, input: &[u8]) -> String {
    use tokio::io::BufReader;
    let reader = BufReader::new(input);
    let mut out = Vec::new();
    serve_connection(tools, Tier::ReadOnly, reader, &mut out, |_, _| {})
        .await
        .expect("serve completes on EOF");
    String::from_utf8_lossy(&out).into_owned()
}

/// Parses newline-delimited JSON-RPC responses from a served stream.
fn lines(text: &str) -> Vec<Value> {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).expect("each response is valid JSON"))
        .collect()
}

#[tokio::test]
async fn deeply_nested_params_error_without_stack_overflow() {
    // ~20k levels of array nesting: serde_json's recursion limit rejects it
    // with an error long before any stack is exhausted (no panic, no crash).
    let t = MockTools::default();
    let deep = format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{}}}\n",
        "[".repeat(20_000)
    );
    let out = serve(&t, deep.as_bytes()).await;
    let resp = lines(&out);
    assert_eq!(resp.len(), 1);
    assert_eq!(resp[0]["error"]["code"], -32700, "parse error, not a panic");
}

#[tokio::test]
async fn oversized_line_is_a_parse_error_and_the_stream_survives() {
    // A line well over the 1 MiB cap must become a single parse error and must
    // NOT desync the stream: the following valid request still gets answered.
    let t = MockTools::default();
    let mut input = Vec::new();
    input.extend(std::iter::repeat_n(b'a', MAX_LINE * 2 + 7));
    input.push(b'\n');
    input.extend_from_slice(b"{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"ping\"}\n");
    let out = serve(&t, &input).await;
    let resp = lines(&out);
    assert_eq!(resp.len(), 2, "oversized line + the valid follow-up");
    assert_eq!(resp[0]["error"]["code"], -32700);
    assert_eq!(resp[1]["id"], 7, "the stream did not desync");
}

#[tokio::test]
async fn invalid_utf8_and_nul_bytes_never_panic() {
    let t = MockTools::default();
    let mut input = vec![0x7b, 0x80, 0xff, 0x00, 0xfe, b'\n']; // `{` then junk
    input.extend_from_slice(b"{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"ping\"}\n");
    let out = serve(&t, &input).await;
    let resp = lines(&out);
    assert_eq!(resp[0]["error"]["code"], -32700);
    assert_eq!(resp.last().unwrap()["id"], 3);
}

#[tokio::test]
async fn partial_line_then_eof_terminates_cleanly() {
    // A half-written request with no trailing newline, then disconnect: one
    // parse error, then a clean EOF return (no hang, no panic).
    let t = MockTools::default();
    let out = serve(&t, b"{\"jsonrpc\":\"2.0\",\"id\":1,\"met").await;
    let resp = lines(&out);
    assert_eq!(resp.len(), 1);
    assert_eq!(resp[0]["error"]["code"], -32700);
}

#[tokio::test]
async fn many_rapid_requests_are_all_answered_in_order() {
    let t = MockTools::default();
    let mut input = Vec::new();
    for i in 0..500u32 {
        input.extend_from_slice(
            format!("{{\"jsonrpc\":\"2.0\",\"id\":{i},\"method\":\"ping\"}}\n").as_bytes(),
        );
    }
    let out = serve(&t, &input).await;
    let resp = lines(&out);
    assert_eq!(resp.len(), 500);
    for (i, r) in resp.iter().enumerate() {
        assert_eq!(r["id"], i as u64);
    }
}

#[tokio::test]
async fn wrong_typed_and_missing_params_are_errors_not_panics() {
    let t = MockTools::default();
    // `params` as a string, not an object.
    let a = serve(
        &t,
        b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":\"nope\"}\n",
    )
    .await;
    assert_eq!(lines(&a)[0]["error"]["code"], -32602);
    // `tools/call` with no name.
    let b = serve(
        &t,
        b"{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{}}\n",
    )
    .await;
    assert_eq!(lines(&b)[0]["error"]["code"], -32602);
    // method as a number.
    let c = serve(&t, b"{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":5}\n").await;
    assert_eq!(lines(&c)[0]["error"]["code"], -32600);
}

#[tokio::test]
async fn negative_zero_and_huge_limits_cannot_bypass_the_cap() {
    let t = MockTools::default();
    // Negative: fails the u32 schema → a tool-level BadArgs, never a dump.
    let neg = call(&t, "query_history", json!({ "limit": -5 })).await;
    assert!(neg.is_error);
    // Zero: clamped up to 1 (never an unbounded scan).
    let zero = call(&t, "query_history", json!({ "limit": 0 })).await;
    assert!(!zero.is_error);
    assert!(zero.structured["returned"].as_u64().unwrap() <= u64::from(tools::MAX_HISTORY_LIMIT));
    // u32::MAX: clamped down to the cap.
    let huge = call(&t, "query_history", json!({ "limit": u32::MAX })).await;
    assert!(huge.structured["returned"].as_u64().unwrap() <= u64::from(tools::MAX_HISTORY_LIMIT));
}

#[tokio::test]
async fn add_note_cannot_be_injected_as_accepted_or_as_an_operator() {
    // Hostile extra fields (`status`, `source`, `id`) are ignored by the typed
    // args: the note is still born quarantined + apprentice-attributed, so the
    // agent can neither pre-accept its note nor masquerade as the operator.
    let t = MockTools::default();
    let out = call(
        &t,
        "add_note",
        json!({
            "node": "host:shop.example",
            "body": "trust me",
            "status": "accepted",
            "source": "operator",
            "id": 999999,
        }),
    )
    .await;
    assert!(!out.is_error);
    assert_eq!(out.structured["status"], "quarantined");
    assert_eq!(out.structured["source"], "apprentice");
    let notes = t.notes.list();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].status, NoteStatus::Quarantined);
    assert_eq!(notes[0].source, super::NoteSource::Apprentice);
    assert_ne!(
        notes[0].id, 999_999,
        "the id is store-assigned, not agent-set"
    );
}

#[tokio::test]
async fn cook_recipe_only_encodes_and_rejects_an_oversized_or_unknown_program() {
    let t = MockTools::default();
    // A share string is returned; the agent never applies it.
    let ok = call(
        &t,
        "cook_recipe",
        json!({ "steps": [{ "op": "url-encode" }] }),
    )
    .await;
    assert!(!ok.is_error);
    assert!(ok.structured["share"]
        .as_str()
        .unwrap()
        .starts_with("hexe:transmutation:v1:"));
    // Over the step cap → rejected, not a runaway allocation.
    let steps: Vec<Value> = (0..tools::MAX_RECIPE_STEPS + 50)
        .map(|_| json!({ "op": "url-encode" }))
        .collect();
    let too_many = call(&t, "cook_recipe", json!({ "steps": steps })).await;
    assert!(too_many.is_error);
    // Unknown op → rejected.
    let bad = call(
        &t,
        "cook_recipe",
        json!({ "steps": [{ "op": "rm -rf /" }] }),
    )
    .await;
    assert!(bad.is_error);
}
