# Proxy & capture

> Subsystem page · part of the [HEXE Wiki](../Home.md). See also
> [Architecture](../01-Architecture.md) and the sibling
> [Transaction store](store.md), [Scope, net & certificates](scope-net-cert.md),
> and [Oracle / OAST](oracle.md) pages. Source is cited `path/file.rs:line`.

## Purpose

The intercepting MITM proxy: HEXE's capture front door — it terminates the
browser's HTTP/1.1, HTTP/2 and WebSocket connections (TLS included), lets the
operator park, edit, forward or drop messages, and streams every exchange into
the one engagement store.

## How it works

**Listener & per-connection serving.** `ProxyServer::start`
(`crates/hexe-core/src/proxy/mod.rs:194`) binds a `TcpListener` and runs an
`accept_loop` (`proxy/mod.rs:237`) that hands each client connection to its own
tokio task (`proxy/session.rs`), per architecture rule 5 (never block the UI
thread). `ProxyConfig` (`proxy/mod.rs:87`) carries the bind address, hooks and
TLS/CA. Two listeners run in practice — the operator's (port 8080) and the
Apprentice agent's (8081) — distinguished downstream by `listener_port` on each
stored row (see [store](store.md)).

**CONNECT / TLS MITM.** The connection dispatcher in `proxy/session.rs` handles
four shapes, documented at `proxy/mod.rs:3-24`:
- Plain absolute-form `GET http://host/…` — target read from the request line,
  rewritten to origin-form (only the request-target bytes change), forwarded
  through the shared upstream `Client`.
- `CONNECT host:port` — answered `200`, then the first client byte is *peeked*.
  A TLS ClientHello is terminated with a per-host leaf minted by the hexe CA
  (`CertAuthority::leaf_for`, name from SNI, falling back to the CONNECT host)
  and served as HTTP/1.1 or HTTP/2 by ALPN (`net/tls.rs`,
  `LazyConfigAcceptor`); anything else is tunnelled raw.
- HTTP/2 to the browser is translated per stream (`proxy/h2srv.rs`,
  `net/h2conv.rs`); upstream negotiates h2 when offered, else downgrades.
- Plain HTTP inside a `CONNECT` (what browsers send for `ws://` through a proxy)
  is served like an intercepted tunnel without TLS.

**Framing policy (request smuggling).** Bytes are relayed untouched, so the
proxy never *repairs* framing — it refuses or isolates it: bare CR / bare LF and
other ambiguous framing are rejected `400` rather than normalised
(`proxy/mod.rs:26+`). This keeps raw bytes authoritative (architecture rule 2).

**Intercept queue (B3).** `InterceptController`
(`crates/hexe-core/src/intercept/controller.rs:293`) is a `ProxyHooks` layer
wrapping the inner hook chain: inner hooks (scope, extensions) run first, then,
if intercept is on and the `InterceptRules` (`intercept/rules.rs`) match, the
message is parked on a oneshot and appended to a FIFO. The UI drives it through
a cloneable `InterceptHandle` (`controller.rs:548`) — plain synchronous methods
that never touch the network: `forward` (`controller.rs:655`, optionally with
edited bytes), `drop` (`controller.rs:696`), `forward_all`
(`controller.rs:710`). It learns of the queue only through
`EngineEvent::InterceptQueued` / `InterceptResolved`. **Nothing parks forever:**
turning intercept off or "forward all" releases every item unmodified, an
optional timeout auto-forwards, and if the client disconnects a drop guard
removes the item (`InterceptAction::ClientGone`). All queue state lives behind
one `std::sync::Mutex` never held across an `.await`, so `Queued` always
precedes the matching `Resolved` and exactly one party resolves each item.

**Rules.** A rule list is an OR of AND-groups (`intercept/rules.rs:1-13`);
matching is ASCII case-insensitive; the default rule skips static assets
(`STATIC_ASSET_PATTERN`, `rules.rs`). Regexes are size-capped
(`REGEX_SIZE_LIMIT`).

**WebSocket relay (B5).** After a `101`, each direction runs its own pump
(`proxy/ws.rs`) so a message parked in the queue never stalls the other
direction. Framing uses a **hand-rolled RFC 6455 codec**
(`crates/hexe-core/src/websocket/frame.rs`): it reads only each frame's 2–14-byte
header to find where the frame ends, then forwards the bytes exactly as received
— same fragmentation, masks, RSV bits, even malformed frames a tester sends on
purpose. Only a message the user *edits* is re-framed (one frame, fresh masking
key toward the server). `permessage-deflate` (`websocket/deflate.rs`) is relayed
compressed and decoded display-only through a bounded `Inflater`; with context
takeover a missed message *poisons* the inflater for that direction. When
WebSocket interception is switched on for an in-scope connection, the proxy
**strips the compression offer from the handshake** (`strip_deflate_offer`) so
edits/drops can't desync the peers' shared LZ77 window. WS messages flow through
the same intercept queue (`InterceptKind::WsToServer` / `WsToClient`, off by
default via `InterceptConfig::ws_to_server`/`ws_to_client`,
`intercept/mod.rs:123`).

**Reaching the store.** Every exchange is reported as an `EngineEvent`
(`proxy/events.rs`, `EngineEvent::WsMessage` for frames). `HistoryRecorder`
(`crates/hexe-core/src/history/recorder.rs:118`) drains those events off the
fan-out and batches them into `HistoryStore::insert` — the proxy→store path. See
[store](store.md).

## Design choices & rationale

- **Hand-rolled WS codec, not `tokio-tungstenite`** (CLAUDE.md B5): a library
  that decodes to messages and re-encodes would rewrite fragmentation, masks and
  RSV bits and refuse the malformed frames a tester *wants* to send. HEXE relays
  each frame's bytes as read and only re-frames user edits. `tokio-tungstenite`
  stays as a dev-dependency for the echo-server tests.
- **`permessage-deflate` stripped on interception, not re-compressed** (CLAUDE.md
  B5): editing/dropping a compressed message desynchronises the shared LZ77
  window, so interception removes the offer from in-scope handshakes rather than
  risk a desync.
- **Bytes relayed untouched; framing refused, not repaired** — preserves raw-byte
  authority (rule 2) and makes the proxy a faithful smuggling-test substrate.
- **Intercept mutex never held across `.await`** — guarantees event ordering and
  single-resolution without an async lock.
- **ECDSA P-256 leaves minted per host on the connection path** — key generation
  is effectively free, so TLS MITM adds no latency (see [cert](scope-net-cert.md)).

## Use cases / when you'd use it

- Capture a browser session into the engagement store for later pivot/search.
- Pause a specific request (filter via intercept rules), edit it by hand, forward
  or drop — the Repeater-style loop before sending to [Recast](recast.md).
- Watch and tamper with live WebSocket traffic frame by frame.
- Run the Apprentice agent through its own listener (8081), auditably separated
  from operator traffic.

## See also

- [Transaction store](store.md) — where captured traffic lands (`HistoryRecorder`).
- [Scope, net & certificates](scope-net-cert.md) — `ScopeHooks`, the upstream
  `Client`, the CA that signs MITM leaves.
- [Architecture](../01-Architecture.md) · [Home](../Home.md)
- UX: `docs/ux/intercept.md`, `docs/ux/proxy-history.md`, `docs/ux/websockets.md`.
