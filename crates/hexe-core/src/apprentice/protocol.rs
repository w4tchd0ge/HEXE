//! A small, hand-rolled MCP server over JSON-RPC 2.0 (§11).
//!
//! We hand-roll rather than pull a heavy MCP crate: the surface is tiny
//! (`initialize`, `tools/list`, `tools/call`, `ping`, the `initialized`
//! notification), we need no client, and a vendored server keeps the MSRV-1.88
//! / permissive-licence bar trivially met. Messages are newline-delimited JSON
//! (the MCP stdio framing), so the same loop serves stdio or a loopback socket.
//!
//! **Never panics on hostile input.** Malformed JSON, a missing/!string
//! method, an oversized line, a huge argument object, an unknown method or
//! tool — each becomes a JSON-RPC error or an `isError` tool result; none
//! crashes the engine.

use serde_json::{json, Value};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

use super::handoff::{self, HandoffDraft};
use super::tier::Tier;
use super::tools::{self, ApprenticeTools};

/// The MCP protocol revision we advertise.
pub const PROTOCOL_VERSION: &str = "2025-06-18";
/// Server name reported in `initialize`.
pub const SERVER_NAME: &str = "hexe-apprentice";
/// Longest single JSON-RPC line accepted (a crafted client cannot OOM us).
pub const MAX_LINE: usize = 1 << 20;

// JSON-RPC 2.0 error codes.
const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

/// Most request lines read ahead while a call is still running, and
/// most bytes of them ([`MAX_QUEUED_BYTES`]). A client that pipelines more
/// simply waits in the socket buffer, in order. From that moment this loop
/// cannot see a hang-up (it would have to read past what it may keep, and
/// a close behind unsent input is not even delivered), so it tells the
/// facade once, [`ApprenticeTools::client_unwatched`] (QA-CQ3-1): a held
/// send never waits unwatched.
const MAX_QUEUED_LINES: usize = 64;

/// Most bytes of request lines read ahead while a call is still running.
const MAX_QUEUED_BYTES: usize = MAX_LINE;

/// A per-connection allow-list laid **over** the offer (T2-A).
///
/// The offer ([`tools::offer_of`]: tier, role, memory mode) decides which
/// tools exist for a caller. A `ToolAllow` can only take tools away from
/// that set: a tool is listed and dispatched when the offer includes it
/// **and** the allow-list permits it. A name the offer does not include
/// stays unknown whatever the list says, so the list can never widen what a
/// caller reaches. The Familiar's bind hands its `allowed_tools` here.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum ToolAllow {
    /// No further narrowing: exactly the offer (every loopback MCP client).
    #[default]
    Offer,
    /// Only these names, and only where the offer includes them. An empty
    /// set permits nothing.
    Only(std::collections::BTreeSet<String>),
}

impl ToolAllow {
    /// An allow-list of exactly `names`.
    pub fn only<I, S>(names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self::Only(names.into_iter().map(Into::into).collect())
    }

    /// Whether the list lets `name` through (the offer is checked apart).
    pub fn permits(&self, name: &str) -> bool {
        match self {
            Self::Offer => true,
            Self::Only(names) => names.contains(name),
        }
    }
}

/// Serves one connection with exactly the offer's tools; see
/// [`serve_connection_allowing`], which this calls with [`ToolAllow::Offer`].
pub async fn serve_connection<T, R, W>(
    tools: &T,
    tier: Tier,
    reader: R,
    writer: W,
    on_call: impl FnMut(&str, bool),
) -> std::io::Result<()>
where
    T: ApprenticeTools,
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    serve_connection_allowing(tools, tier, &ToolAllow::Offer, reader, writer, on_call).await
}

/// Serves one newline-delimited JSON-RPC connection to completion (EOF). Reads
/// requests from `reader`, writes responses to `writer`. Returns on EOF or a
/// transport error; never panics on message content. `on_call` is invoked with
/// the tool name after each `tools/call` (for the drawer's activity log).
///
/// **The reader is watched while a call runs** (CQ-10): a call can wait a
/// long time (a held send waits for the operator), and a client that closes
/// meanwhile must be noticed then, not after the answer. On EOF or a read
/// error during a call, [`ApprenticeTools::client_gone`] is told at once
/// (the facade denies what the connection has waiting); the call still runs
/// to its end and its answer is written if the peer can still read it (a
/// one-shot client that closed only its sending side gets its answers).
/// Lines that arrive during a call are kept, in order, and served after it
/// (bounded: see [`MAX_QUEUED_LINES`] for what happens past the bound).
///
/// `allow` narrows the offer for this connection ([`ToolAllow`]): a tool it
/// does not permit is neither listed nor dispatched.
pub async fn serve_connection_allowing<T, R, W>(
    tools: &T,
    tier: Tier,
    allow: &ToolAllow,
    mut reader: R,
    mut writer: W,
    mut on_call: impl FnMut(&str, bool),
) -> std::io::Result<()>
where
    T: ApprenticeTools,
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut lines = LineReader::default();
    let mut queued: std::collections::VecDeque<String> = std::collections::VecDeque::new();
    let mut queued_bytes = 0usize;
    // The read-ahead overflowed once: the facade was told.
    let mut unwatched = false;
    // Set once the reader ended (EOF: `Ok`) or failed (`Err`).
    let mut closed: Option<std::io::Result<()>> = None;
    loop {
        let line = match queued.pop_front() {
            Some(line) => {
                queued_bytes = queued_bytes.saturating_sub(line.len());
                line
            }
            None => match closed.take() {
                Some(end) => return end,
                None => match lines.next(&mut reader).await? {
                    Some(line) => line,
                    None => return Ok(()), // EOF
                },
            },
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let handled = {
            let call = handle_line(tools, tier, allow, trimmed);
            tokio::pin!(call);
            loop {
                if closed.is_some() {
                    break (&mut call).await;
                }
                if queued.len() >= MAX_QUEUED_LINES || queued_bytes >= MAX_QUEUED_BYTES {
                    // Nothing more may be read, so nothing watches for a
                    // hang-up: the facade denies what waits (once; it
                    // stays denied for this connection).
                    if !unwatched {
                        unwatched = true;
                        tools.client_unwatched();
                    }
                    break (&mut call).await;
                }
                tokio::select! {
                    biased;
                    out = &mut call => break out,
                    // Cancel-safe: `LineReader` keeps a half-read line.
                    next = lines.next(&mut reader) => match next {
                        Ok(Some(line)) => {
                            queued_bytes += line.len();
                            queued.push_back(line);
                        }
                        Ok(None) => {
                            tools.client_gone();
                            closed = Some(Ok(()));
                        }
                        Err(e) => {
                            tools.client_gone();
                            closed = Some(Err(e));
                        }
                    },
                }
            }
        };
        if let Some((response, call)) = handled {
            if let Some((name, is_error)) = call {
                on_call(&name, is_error);
            }
            // One write per response line (QA-1687): the line and its `\n`
            // leave together, so no half-line waits on a delayed ACK.
            let mut out = response.into_bytes();
            out.push(b'\n');
            writer.write_all(&out).await?;
            writer.flush().await?;
        }
    }
}

/// Reads capped lines, keeping a half-read line across calls, so
/// [`LineReader::next`] is cancel-safe (it is polled beside a running tool
/// call and dropped when the call ends first).
#[derive(Default)]
struct LineReader {
    kept: Vec<u8>,
    total: usize,
    oversized: bool,
}

impl LineReader {
    /// Reads one line, keeping at most [`MAX_LINE`] bytes but still consuming
    /// (and discarding) the rest of an oversized line so it cannot exhaust
    /// memory and does not desync the stream. `None` on EOF; an oversized
    /// line yields a deliberately non-JSON marker handled as a parse error by
    /// the caller. The only await is `fill_buf`, and every byte it hands
    /// over is recorded in `self` before the next one: dropping the future
    /// loses nothing.
    async fn next<R: AsyncBufRead + Unpin>(
        &mut self,
        reader: &mut R,
    ) -> std::io::Result<Option<String>> {
        loop {
            let available = reader.fill_buf().await?;
            if available.is_empty() {
                break; // EOF
            }
            match memchr::memchr(b'\n', available) {
                Some(pos) => {
                    let take = pos + 1;
                    if !self.oversized {
                        let room = MAX_LINE.saturating_sub(self.kept.len());
                        let keep = available.get(..take.min(room)).unwrap_or_default();
                        self.kept.extend_from_slice(keep);
                        if take > room {
                            self.oversized = true;
                        }
                    }
                    reader.consume(take);
                    self.total += take;
                    break;
                }
                None => {
                    let len = available.len();
                    if !self.oversized {
                        let room = MAX_LINE.saturating_sub(self.kept.len());
                        if len >= room {
                            self.kept
                                .extend_from_slice(available.get(..room).unwrap_or_default());
                            self.oversized = true;
                        } else {
                            self.kept.extend_from_slice(available);
                        }
                    }
                    reader.consume(len);
                    self.total += len;
                }
            }
        }
        let done = std::mem::take(self);
        if done.total == 0 {
            return Ok(None);
        }
        Ok(Some(if done.oversized {
            "\u{0}oversized".to_owned() // non-JSON: becomes a parse error
        } else {
            String::from_utf8_lossy(&done.kept).into_owned()
        }))
    }
}

/// Handles one request line. Returns `(response_json, call_info)` where the
/// response is `None` for a notification and `call_info` is `Some((tool,
/// is_error))` only for a `tools/call`.
async fn handle_line<T: ApprenticeTools>(
    tools: &T,
    tier: Tier,
    allow: &ToolAllow,
    raw: &str,
) -> Option<(String, Option<(String, bool)>)> {
    let value: Value = match serde_json::from_str(raw) {
        Ok(v) => v,
        Err(_) => return Some((error_line(Value::Null, PARSE_ERROR, "parse error"), None)),
    };
    // Batches are not supported (MCP 2025-06-18 removed them); refuse clearly.
    let Value::Object(obj) = &value else {
        return Some((
            error_line(Value::Null, INVALID_REQUEST, "expected a JSON-RPC object"),
            None,
        ));
    };
    let id = obj.get("id").cloned();
    let method = obj.get("method").and_then(Value::as_str);
    let params = obj.get("params").cloned().unwrap_or(Value::Null);

    let Some(method) = method else {
        // No method: only valid if it is a response we do not expect; refuse
        // (a notification without a method is simply ignored).
        return id.map(|id| (error_line(id, INVALID_REQUEST, "missing method"), None));
    };

    // Notifications (no id) are handled silently (`?` returns None here).
    let id = id?;

    match method {
        "initialize" => Some((result_line(id, initialize_result(tier)), None)),
        "ping" => Some((result_line(id, json!({})), None)),
        "tools/list" => Some((
            result_line(
                id,
                tools::list_tools_where(tools::offer_of(tools, tier), |name| allow.permits(name)),
            ),
            None,
        )),
        "tools/call" => {
            let (resp, call) = tools_call(tools, tier, allow, id, params).await;
            Some((resp, call))
        }
        other => Some((
            error_line(id, METHOD_NOT_FOUND, &format!("unknown method `{other}`")),
            None,
        )),
    }
}

async fn tools_call<T: ApprenticeTools>(
    tools: &T,
    tier: Tier,
    allow: &ToolAllow,
    id: Value,
    params: Value,
) -> (String, Option<(String, bool)>) {
    let name = params.get("name").and_then(Value::as_str);
    let Some(name) = name else {
        // AP1: a refused call is a Refusal handoff (the reply is unchanged).
        if let Some(log) = tools.handoffs() {
            log.record(super::handoff::HandoffDraft::refusal(
                super::handoff::nameless_call_refusal(tier),
            ));
        }
        return (
            error_line(id, INVALID_PARAMS, "tools/call needs a `name`"),
            None,
        );
    };
    let name = name.to_owned();
    if !allow.permits(&name) {
        // Outside this connection's allow-list: unknown to the caller, exactly
        // like a tool outside the offer, and never dispatched (T2-A). The
        // refusal is recorded the way `call_tool` records an unoffered tool.
        tools::record_draft(
            tools,
            HandoffDraft::refusal(handoff::unoffered_tool_refusal(
                &name,
                tools::offer_of(tools, tier),
            )),
        );
        return (
            error_line(id, INVALID_PARAMS, &format!("unknown tool `{name}`")),
            Some((name, true)),
        );
    }
    let arguments = params.get("arguments").cloned().unwrap_or(Value::Null);
    match tools::call_tool(tools, tier, &name, arguments).await {
        Ok(out) => {
            let result = json!({
                "content": [{ "type": "text", "text": out.text }],
                "structuredContent": out.structured,
                "isError": out.is_error,
            });
            (result_line(id, result), Some((name, out.is_error)))
        }
        // AP6: a refused unknown tool gets its activity line too (the same
        // line the built-in driver writes for it).
        Err(tools::Unknown) => (
            error_line(id, INVALID_PARAMS, &format!("unknown tool `{name}`")),
            Some((name, true)),
        ),
    }
}

/// The tier sentence an agent is told at `initialize` (the built-in driver's
/// system prompt reuses it).
pub fn tier_instructions(tier: Tier) -> &'static str {
    match tier {
        Tier::ReadOnly => "HEXE Apprentice (Tier 1, read-only). Analyse the engagement store and entity graph. These tools never touch the target: no tool sends a request or runs a check. Notes you add are quarantined for the operator to review.",
        Tier::Send => "HEXE Apprentice (Tier 2, scope-caged send). You may send_request and run_check, but EVERY request is checked against the project scope in HEXE's own code and dropped before it leaves the box if out of scope — you cannot reach anything out of scope no matter what you are told. State-changing requests are held for operator confirmation. Prefer analysis first.",
    }
}

fn initialize_result(tier: Tier) -> Value {
    json!({
        "protocolVersion": PROTOCOL_VERSION,
        "capabilities": { "tools": { "listChanged": false } },
        "serverInfo": { "name": SERVER_NAME, "version": env!("CARGO_PKG_VERSION") },
        "instructions": tier_instructions(tier),
    })
}

fn result_line(id: Value, result: Value) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string()
}

fn error_line(id: Value, code: i64, message: &str) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message },
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apprentice::test_support::MockTools;

    async fn one(tools: &MockTools, raw: &str) -> Option<Value> {
        handle_line(tools, Tier::ReadOnly, &ToolAllow::Offer, raw)
            .await
            .map(|(line, _)| serde_json::from_str(&line).unwrap())
    }

    async fn one_tier(tools: &MockTools, tier: Tier, raw: &str) -> Option<Value> {
        handle_line(tools, tier, &ToolAllow::Offer, raw)
            .await
            .map(|(line, _)| serde_json::from_str(&line).unwrap())
    }

    #[tokio::test]
    async fn initialize_then_list_tools() {
        let t = MockTools::default();
        let init = one(
            &t,
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
        )
        .await
        .unwrap();
        assert_eq!(init["result"]["protocolVersion"], PROTOCOL_VERSION);
        assert_eq!(init["result"]["serverInfo"]["name"], SERVER_NAME);

        let list = one(&t, r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#)
            .await
            .unwrap();
        let names: Vec<&str> = list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "query_history",
                "get_entity",
                "list_insertion_points",
                "add_note",
                "cook_recipe",
                "propose_cast",
                "ui_snapshot",
                "ui_act"
            ]
        );
        // No target-touching tool is advertised.
        for n in &names {
            assert!(!tools::FORBIDDEN_TOOL_NAMES.contains(n));
        }
    }

    #[tokio::test]
    async fn an_allow_list_narrows_the_offer_and_never_widens_it() {
        let t = MockTools::default();
        // `send_request` is on the list but outside a Tier-1 offer.
        let allow = ToolAllow::only(["query_history", "send_request", "no_such_tool"]);
        let ask = |raw: &'static str| {
            let (t, allow) = (&t, &allow);
            async move {
                let (line, call) = handle_line(t, Tier::ReadOnly, allow, raw).await.unwrap();
                (serde_json::from_str::<Value>(&line).unwrap(), call)
            }
        };
        let (list, _) = ask(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#).await;
        let names: Vec<&str> = list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["query_history"]);

        let (ok, _) = ask(
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"query_history"}}"#,
        )
        .await;
        assert_eq!(ok["result"]["isError"], false);

        // Offered, not allowed: unknown, never dispatched (no note is written).
        let (cut, call) = ask(
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"add_note","arguments":{"node":"request:1","body":"b"}}}"#,
        )
        .await;
        assert_eq!(cut["error"]["code"], INVALID_PARAMS);
        assert_eq!(call, Some(("add_note".to_owned(), true)));
        assert!(t.notes.list().is_empty());

        // Allowed, not offered: still unknown.
        for raw in [
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"send_request","arguments":{"url":"http://a.test/"}}}"#,
            r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"no_such_tool"}}"#,
        ] {
            let (v, _) = ask(raw).await;
            assert_eq!(v["error"]["code"], INVALID_PARAMS, "{v}");
        }
        // Each refusal is a recorded handoff, like any unoffered tool.
        assert_eq!(t.handoffs.snapshot().len(), 3);

        // Nothing allowed: nothing listed.
        let none = ToolAllow::only(Vec::<String>::new());
        let (line, _) = handle_line(
            &t,
            Tier::Send,
            &none,
            r#"{"jsonrpc":"2.0","id":6,"method":"tools/list"}"#,
        )
        .await
        .unwrap();
        let v: Value = serde_json::from_str(&line).unwrap();
        assert!(v["result"]["tools"].as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn notification_gets_no_response() {
        let t = MockTools::default();
        assert!(one(
            &t,
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#
        )
        .await
        .is_none());
    }

    #[tokio::test]
    async fn malformed_and_unknown_never_panic() {
        let t = MockTools::default();
        let parse = one(&t, "{ not json").await.unwrap();
        assert_eq!(parse["error"]["code"], PARSE_ERROR);

        let batch = one(&t, "[1,2,3]").await.unwrap();
        assert_eq!(batch["error"]["code"], INVALID_REQUEST);

        let unknown = one(&t, r#"{"jsonrpc":"2.0","id":9,"method":"wat"}"#)
            .await
            .unwrap();
        assert_eq!(unknown["error"]["code"], METHOD_NOT_FOUND);

        let bad_tool = one(
            &t,
            r#"{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"send_request","arguments":{}}}"#,
        )
        .await
        .unwrap();
        assert_eq!(bad_tool["error"]["code"], INVALID_PARAMS);
    }

    /// AP6: an unknown tool reports its call too (refused), so the activity
    /// log has its line, as it has for the built-in driver.
    #[tokio::test]
    async fn an_unknown_tool_reports_a_refused_call() {
        use tokio::io::BufReader;
        let t = MockTools::default();
        let input = br#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"set_tier"}}
"#
        .to_vec();
        let mut output = Vec::new();
        let mut calls = Vec::new();
        serve_connection(
            &t,
            Tier::ReadOnly,
            BufReader::new(&input[..]),
            &mut output,
            |n, e| calls.push((n.to_owned(), e)),
        )
        .await
        .unwrap();
        assert_eq!(calls, vec![("set_tier".to_owned(), true)]);
        assert!(String::from_utf8(output).unwrap().contains("unknown tool"));
    }

    #[tokio::test]
    async fn cook_recipe_call_returns_a_share_string() {
        let t = MockTools::default();
        let call = one(
            &t,
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"cook_recipe","arguments":{"steps":[{"op":"url-encode"}]}}}"#,
        )
        .await
        .unwrap();
        assert_eq!(call["result"]["isError"], false);
        let share = call["result"]["structuredContent"]["share"]
            .as_str()
            .unwrap();
        assert!(share.starts_with("hexe:transmutation:v1:"));
    }

    #[tokio::test]
    async fn bad_arguments_are_an_iserror_not_a_crash() {
        let t = MockTools::default();
        let call = one(
            &t,
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"get_entity","arguments":{"wrong":1}}}"#,
        )
        .await
        .unwrap();
        // Tool exists, args invalid → a tool-level error result, not a crash.
        assert_eq!(call["result"]["isError"], true);
    }

    #[tokio::test]
    async fn serve_connection_round_trips_over_a_pipe() {
        use tokio::io::BufReader;
        let t = MockTools::default();
        let input = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}\n".to_vec();
        let reader = BufReader::new(&input[..]);
        let mut output = Vec::new();
        let mut calls = Vec::new();
        serve_connection(&t, Tier::ReadOnly, reader, &mut output, |n, _| {
            calls.push(n.to_owned())
        })
        .await
        .unwrap();
        let text = String::from_utf8(output).unwrap();
        assert!(text.contains("query_history"));
        assert!(calls.is_empty());
    }

    const PARKED_CALL: &str = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"query_history","arguments":{}}}"#;

    fn parked_tools() -> MockTools {
        MockTools {
            park: Some(std::sync::Arc::new(tokio::sync::Notify::new())),
            ..MockTools::default()
        }
    }

    /// CQ-10: nothing read the socket while a call waited, so a client that
    /// hung up was noticed only when the call ended (for a held send: after
    /// the operator approved it). The reader is watched during a call: EOF
    /// tells the facade at once, and the connection ends when the call does.
    #[tokio::test]
    async fn a_hang_up_during_a_waiting_call_is_noticed_at_once() {
        use std::sync::atomic::Ordering;
        use tokio::io::{AsyncWriteExt, BufReader};
        let t = std::sync::Arc::new(parked_tools());
        let (mut client, server) = tokio::io::duplex(4096);
        let (read, write) = tokio::io::split(server);
        let tools = t.clone();
        let serving = tokio::spawn(async move {
            serve_connection(
                &*tools,
                Tier::ReadOnly,
                BufReader::new(read),
                write,
                |_, _| {},
            )
            .await
        });
        client
            .write_all(format!("{PARKED_CALL}\n").as_bytes())
            .await
            .unwrap();
        // The call is parked and the client is still there: nothing yet.
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert_eq!(t.gone.load(Ordering::SeqCst), 0);
        assert!(!serving.is_finished());
        // The client dies.
        drop(client);
        let ended = tokio::time::timeout(std::time::Duration::from_secs(5), serving)
            .await
            .expect("the connection ends without anyone approving")
            .unwrap();
        // The answer had nowhere to go: a write error is a fine end too.
        let _ = ended;
        assert_eq!(t.gone.load(Ordering::SeqCst), 1, "told exactly once");
    }

    /// Ends a hang and measures nothing.
    const HANG: std::time::Duration = std::time::Duration::from_secs(60);

    /// CQ-10: watching the reader during a call must lose no request. Lines
    /// that arrive while a call waits (here in odd-sized pieces, so a line
    /// is half-read when the call ends) are answered after it, in order.
    #[tokio::test]
    async fn requests_sent_during_a_waiting_call_are_answered_in_order() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let t = std::sync::Arc::new(parked_tools());
        let park = t.park.clone().unwrap();
        let (client, server) = tokio::io::duplex(64);
        let (read, write) = tokio::io::split(server);
        let tools = t.clone();
        let serving = tokio::spawn(async move {
            serve_connection(
                &*tools,
                Tier::ReadOnly,
                BufReader::with_capacity(16, read),
                write,
                |_, _| {},
            )
            .await
        });
        let (client_read, mut client_write) = tokio::io::split(client);
        let mut input = format!("{PARKED_CALL}\n");
        // More than the read-ahead cap, so the rest waits in the pipe.
        let pings = MAX_QUEUED_LINES * 2 + 3;
        for i in 0..pings {
            input.push_str(&format!(
                "{{\"jsonrpc\":\"2.0\",\"id\":{},\"method\":\"ping\"}}\n",
                100 + i
            ));
        }
        let writer = tokio::spawn(async move {
            for piece in input.as_bytes().chunks(7) {
                client_write.write_all(piece).await.unwrap();
            }
            client_write
        });
        // Let the lines pile up behind the parked call, then let it go.
        // QA-CQ3-1: past the read-ahead the facade is told, once, that the
        // connection can no longer be watched. Waited for, since a busy
        // machine needs longer than any fixed pause.
        let told = async {
            while t.unwatched.load(std::sync::atomic::Ordering::SeqCst) == 0 {
                tokio::time::sleep(std::time::Duration::from_millis(2)).await;
            }
        };
        tokio::time::timeout(HANG, told)
            .await
            .expect("the facade is told");
        assert_eq!(t.gone.load(std::sync::atomic::Ordering::SeqCst), 0);
        park.notify_one();
        let mut reader = BufReader::new(client_read);
        let mut ids = Vec::new();
        for _ in 0..=pings {
            let mut line = String::new();
            tokio::time::timeout(HANG, reader.read_line(&mut line))
                .await
                .expect("every request is answered")
                .unwrap();
            let v: Value = serde_json::from_str(&line).unwrap();
            ids.push(v["id"].as_u64().unwrap());
        }
        let mut want = vec![1u64];
        want.extend((0..pings).map(|i| 100 + i as u64));
        assert_eq!(ids, want);
        drop(writer.await.unwrap());
        drop(reader);
        let _ = tokio::time::timeout(HANG, serving)
            .await
            .expect("EOF ends the connection");
        assert_eq!(
            t.unwatched.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "told exactly once"
        );
    }

    /// Records every `poll_write` so a test can count how many writes each
    /// response line took (QA-1687).
    #[derive(Default)]
    struct CountingWriter {
        writes: Vec<Vec<u8>>,
    }

    impl tokio::io::AsyncWrite for CountingWriter {
        fn poll_write(
            mut self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
            buf: &[u8],
        ) -> std::task::Poll<std::io::Result<usize>> {
            self.writes.push(buf.to_vec());
            std::task::Poll::Ready(Ok(buf.len()))
        }
        fn poll_flush(
            self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            std::task::Poll::Ready(Ok(()))
        }
        fn poll_shutdown(
            self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            std::task::Poll::Ready(Ok(()))
        }
    }

    #[tokio::test]
    async fn each_response_line_leaves_in_exactly_one_write() {
        use tokio::io::BufReader;
        let t = MockTools::default();
        // A burst: successes, method-not-found, a parse error, a tool error.
        let mut input = Vec::new();
        for i in 0..50 {
            input.extend_from_slice(
                format!("{{\"jsonrpc\":\"2.0\",\"id\":{i},\"method\":\"ping\"}}\n").as_bytes(),
            );
        }
        input.extend_from_slice(b"{\"jsonrpc\":\"2.0\",\"id\":90,\"method\":\"nope\"}\n");
        input.extend_from_slice(b"not json\n");
        input.extend_from_slice(
            br#"{"jsonrpc":"2.0","id":91,"method":"tools/call","params":{"name":"cook_recipe","arguments":{}}}"#,
        );
        input.push(b'\n');
        let mut out = CountingWriter::default();
        serve_connection(
            &t,
            Tier::ReadOnly,
            BufReader::new(&input[..]),
            &mut out,
            |_, _| {},
        )
        .await
        .unwrap();
        assert_eq!(out.writes.len(), 53, "one write per response");
        for w in &out.writes {
            // Each write is one whole line: exactly one `\n`, at the end, and
            // the bytes before it are the JSON-RPC response unchanged.
            assert_eq!(w.last(), Some(&b'\n'));
            assert_eq!(memchr::memchr_iter(b'\n', w).count(), 1);
            let v: Value = serde_json::from_slice(&w[..w.len() - 1]).unwrap();
            assert_eq!(v["jsonrpc"], "2.0");
        }
    }

    #[tokio::test]
    async fn tier1_never_lists_or_dispatches_the_send_tools() {
        let t = MockTools::default();
        // tools/list at Tier 1 omits the send tools.
        let list = one(&t, r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#)
            .await
            .unwrap();
        let names: Vec<String> = list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect();
        assert!(!names
            .iter()
            .any(|n| n == "send_request" || n == "run_check"));
        // A Tier-1 tools/call of a send tool is an unknown tool, not a send.
        let call = one(
            &t,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"send_request","arguments":{"url":"http://x/"}}}"#,
        )
        .await
        .unwrap();
        assert_eq!(call["error"]["code"], INVALID_PARAMS);
    }

    #[tokio::test]
    async fn tier2_lists_the_send_tools() {
        let t = MockTools::default();
        let list = one_tier(
            &t,
            Tier::Send,
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
        )
        .await
        .unwrap();
        let names: Vec<String> = list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect();
        assert!(names.iter().any(|n| n == "send_request"));
        assert!(names.iter().any(|n| n == "run_check"));
        // The default facade refuses to send (no Tier-2 backing) — an isError,
        // never a panic.
        let call = one_tier(
            &t,
            Tier::Send,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"send_request","arguments":{"url":"http://x/"}}}"#,
        )
        .await
        .unwrap();
        assert_eq!(call["result"]["isError"], true);
    }
}
