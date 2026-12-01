# Familiar ⇄ HEXE wire protocol — v0 DRAFT

**Status: DRAFT, HEXE-owned.** This is the rulebook for the seam between HEXE and the
Familiar runtime (an operator-run executable). HEXE implements it; the Familiar's `fake-hexe` harness must
conform to it. Where HEXE needs to differ, **change this spec first**, then the Familiar
conforms. See [`COORDINATION.md`](COORDINATION.md) for status and tickets.

This v0 **adopts the Familiar's already-implemented proposal** (`crates/transport`,
`crates/bind`, `crates/mcpclient`) as the baseline, because it is reasonable and exists.
Open items are marked **[OPEN]**.

---

## 0. Layers

```
┌─ Familiar host (operator-run)─┐        ┌─ HEXE (hub) ────────────────┐
│ familiar-server  (listens)    │        │ Tier-3 Familiar driver      │
│  ├ bind handshake (speaks 1st)│◀──────▶│  ├ transport client (dials) │
│  ├ MCP client (tools)         │ byte   │  ├ MCP server (tool surface)│
│  └ control/read client        │ duplex │  └ control/read API + tab   │
└───────────────────────────────┘ (mux)  └─────────────────────────────┘
(The Familiar LISTENS on an operator-opened port; HEXE CONNECTS IN, then the
Familiar speaks first in the bind handshake. No qrexec/Qubes — host setup is the operator's.)
```

**Four** logical streams — **bind/handshake**, **MCP**, **control/read (API)**, and an
**egress PROXY** stream — multiplexed over **one** byte-duplex connection (see §1). Scope + egress are
enforced at HEXE's boundary; the Familiar holds a read-only copy.

---

## 1. Transport — byte-duplex + mux

- **One byte-duplex connection** carries everything. **The Familiar executable listens on an
  operator-opened port; HEXE connects in** at `host:port` with the pre-shared token (final,
  2026-11-30). **How the host is provisioned, networked and isolated is operator config,
  outside this contract** — no qrexec/Qubes/VM mechanism here. HEXE's one host convenience: its
  GUI may spawn a Docker container and dial it; any other host, the operator runs the executable
  and gives HEXE its `host:port` + token.
- The channel is a plain byte-duplex; the frame codec and mux below ride any such stream, and
  **FT1 is already stream-agnostic** (`AsyncRead`/`AsyncWrite`) — neither the host nor the
  connect-direction touches the wire.
- Familiar-side transport modes (its repo, impl `fd1a19f`):
  - **`tcp` — production:** `FAMILIAR_LISTEN=<host:port>`; the Familiar **binds, listens, and
    accepts HEXE's single inbound connection** (`TCP_NODELAY`). **HEXE is the client**, connecting
    with `host:port` + the pre-shared token. This is the documented production direction.
  - **`unix` — default, dev/test:** the Familiar **dials out** to a Unix socket (`fake-hexe`
    listens). Not production.
  - **`stdio`:** operator-wired pipe.
  HEXE only needs the production `host:port` + token. Production inbound-only TCP **strengthens
  I1**: the channel flips outbound→inbound (an inbound `TcpListener` confined to `channel.rs`,
  the sole egress-lint exemption), so the Familiar opens no outbound target socket — all target
  access rides `hexe-mcp` on the accepted stream; the only sanctioned Familiar outbound is its
  LLM (local or via HEXE per I7).
- **Frame format** (baseline = Familiar `familiar_transport`):
  `len(LE u32, payload only) || tag(u8) || payload[len]`. `MAX_FRAME = 16 MiB`; a reader
  **rejects** a length prefix over `MAX_FRAME` before allocating (hostile-input safe).
- **Stream tags:** `HANDSHAKE = 0x00`, `MCP = 0x01`, `API = 0x02`, `PROXY = 0x03`.
- **Order:** the **bind handshake runs first** (`HANDSHAKE`) over the raw halves (§2). On
  success the same halves are handed to the **mux** (`Channel::start`), which then carries
  `MCP`, `API`, and `PROXY` as separate tagged sub-streams.
- Line/frame caps: MCP lines capped at **1 MiB** (matches HEXE `apprentice::protocol::MAX_LINE`);
  frames capped at `MAX_FRAME`. Every length bounded before allocation.

One muxed byte-duplex carries all four streams (final).

---

## 2. Bind handshake (auth + scope/egress intake)

Runs once, before the mux. Baseline = Familiar `crates/bind`.

**Familiar → HEXE — `Hello`:**
```
Hello { proto_version: u32 (=1), token: String }
```

**HEXE → Familiar — `BindResponse`** (an ok/rejected envelope):
```
BindResponse  — internally tagged on "status" (serde snake_case). The ok variant FLATTENS
BindContext's fields beside "status" (they are NOT nested under a "context" key):
  { "status": "ok",       <BindContext fields inline> }
  { "status": "rejected", <BindRejected fields; includes reason> }

BindContext  — fields appear inline beside "status":"ok":
  project:       Project { id, name },
  scope:         Scope   { targets: [String] }, // hosts / CIDRs / URL prefixes, HEXE's spelling
  egress:        EgressPolicy { mode: String, tags: [String] },  // [OPEN T5] values
  allowed_tools: [String],                      // tool names HEXE permits this session (the tier)
}
```
> Shape confirmed byte-identical in **both** repos (2026-11-29): HEXE fixture `wire-v1.hex` +
> FT1 code, and the Familiar `bind` crate
> (`#[serde(tag = "status", rename_all = "snake_case")] enum BindResponse { Ok(BindContext),
> Rejected(BindRejected) }` → flat on the wire). Field is **`allowed_tools`** (not `tools`).
> The rejected path's exact fields are pinned by the shared golden fixture — the Familiar must
> deserialize the `bind_rejected` frame unchanged (its conformance test catches any drift).

- **Version check:** HEXE rejects a `proto_version` it does not support **inside HEXE,
  before the bind provider is consulted** — a mismatch returns `rejected`, it never reaches
  scope/egress logic. Bump `proto_version` on any breaking change to this doc.

### 2.1 HEXE server behaviors (FT1, stricter than the reference but wire-compatible)

These are deliberate HEXE-side hardening choices; the Familiar client already tolerates them:
- **Replies on a bad Hello.** A malformed / wrong-tag / oversize Hello gets a best-effort
  `rejected` reply (the reference `accept_bind` returns silently). Harmless to the client.
- **Limits:** Hello capped at **64 KiB**; handshake must complete within **10 s**; each mux
  sub-stream has a **32 MiB inbound byte budget**. All within `MAX_FRAME`, so wire-compatible.
- **Unknown mux tags are dropped and counted** (not a teardown) — matches the reference.
- **Typed errors:** clean EOF = `Closed`, mid-frame EOF = `Truncated` (internal to HEXE).
- **Token:** **long-lived pre-shared** (operator decision 2026-11-30, resolves T3 token
  lifecycle). The operator places **one token at host provisioning** (HEXE does not manage the
  host), `0600` on the host; the Familiar **reads it each boot** and presents it in **every**
  `Hello` — **not per-connection, no unlink, no TTL**. HEXE **validates it and binds to the
  project on each bind**; rotation is **manual**. **Accepted tradeoff:** a leaked token is
  replayable for the host's lifetime (this corrects the earlier "single-session" framing). See §5.
- **Scope/egress are read-only** on the Familiar side (invariants I2, I5). The Familiar
  never widens them; HEXE re-checks at its own boundary on every tool call (I3).

---

## 3. MCP layer (tools)

JSON-RPC 2.0, newline-delimited, same framing as HEXE's Apprentice server
(`apprentice/protocol.rs`). Methods: `initialize`, `tools/list`, `tools/call`, `ping`,
`initialized` notification.

**[OPEN]** The Familiar's current `mcpclient` skips `initialize` ("no handshake in this
phase"). **Resolution for v0:** the Familiar MUST send `initialize` against the real HEXE
server (HEXE advertises proto `2025-06-18`). `fake-hexe` and `mcpclient` get updated to do
so. Schemas are discovered from `tools/list` at runtime, never hard-coded.

### 3.1 Tiers

| Tier | Tools | Posture |
|---|---|---|
| **1 — ReadOnly** (default) | `query_history`, `get_entity`, `list_insertion_points`, `add_note`, `cook_recipe` | None touches the target. |
| **2 — Send** (opt-in) | + `send_request`, `run_check` | Scope-caged; **mutating methods held for operator confirmation.** |
| **3 — Familiar** (opt-in) | + full target-touching set (§3.2) | Autonomous loop; **destructive / out-of-pattern actions still gate to operator (I6).** |

The `tools` list in `BindContext` (§2) is the authoritative allow-list for a given bind;
`tools/list` must not exceed it.

### 3.2 Tier-3 tool surface — **[OPEN T2, HEXE to build]**

The Familiar expects these over MCP. Each maps to a real HEXE module and MUST route through
HEXE (so it lands in HEXE's records, I3) and be scope-caged at HEXE's boundary:

| Tool | Maps to (HEXE) | Egress tag |
|---|---|---|
| `run_nmap`, `run_ffuf`, `run_nxc` | tool runner / service actions (S3/S4, L-series) | attack |
| `scan` | scanner engine (M5 `ScanRunner`) | attack |
| `send_request` | F2 `SendEngine` (already Tier-2) | attack |
| `oast` | OAST/Oracle (K-series) | research/attack **[OPEN T5]** |
| `traffic_search` | history store FTS5 query | none (read) |
| `graph_write` | entity-graph promotion (M8/M9, I8) | none (local→HEXE) |
| `canary_*` | canary engine (M7) | none |

**Exact JSON schemas are discovered via `tools/list`** once HEXE exposes them — this table
is the surface, not the signatures.

---

## 4. Control/read API (drives the Familiar tab) — **[OPEN T4, contract drafted]**

A request/response envelope + a **resumable live stream** over the mux, so the HEXE Familiar
tab can:
- show the running tier, the autonomous loop's state, tool-call activity;
- surface **HITL gate events** (I6): a destructive/out-of-pattern action parks awaiting the
  operator's approve/deny, **fail-closed** (hide/halt/quit/timeout = deny);
- resume the live stream after a reconnect without losing events.

Baseline = the Familiar's existing control/read API framing. HEXE confirms it owns the tab
side and the envelope schema.

---

## 5. Lifecycle

**HEXE connects IN to the Familiar; it does not manage the host.** The Familiar executable
**listens on an operator-opened port**; **HEXE is the client that connects in** at `host:port`
with the pre-shared token (operator decision 2026-11-30, final). How the host is provisioned,
networked and isolated is **operator config** — HEXE speaks no qrexec/Qubes/VM mechanism. HEXE's
one host convenience: its GUI **may spawn a Docker container** and dial it; for any other host
the operator runs the executable and enters its `host:port` + token.

> **Fail-closed egress (I1)** depends on how the **operator** isolates the host (their setup —
> e.g. opening only the one port HEXE needs). HEXE provides the mediated channel and can surface
> the posture in its connection GUI; a non-isolated host is allowed behind a red warning (not
> gated), per the operator's 2026-11-29 call. HEXE prescribes no VM/container isolation mechanism.
> See [`familiar-connection-gui.md`](familiar-connection-gui.md).

1. **Connect:** HEXE dials the Familiar's `host:port`. (Connect-direction is independent of
   handshake order — the Familiar still speaks first, below; no wire change.)
2. **Bind:** over `HANDSHAKE`, the Familiar sends `Hello{proto_version,token}` → HEXE replies
   `BindResponse` (§2); HEXE validates the token and binds to the project.
3. **Run:** mux starts; MCP + control/read + PROXY flow; every network tool routes through HEXE.
4. **Banish (T6 — DECIDED):** HEXE sends a graceful `banish` on the `API` stream; the Familiar
   flushes pending promotions and acknowledges (~5 s); **then HEXE disconnects.** HEXE does not
   stop the host — its lifecycle is the operator's. Nothing is lost: findings still `pending` in
   the Familiar's local store are promoted on the next connect (relaxed I8 — on-demand promotion).

---

## 6. Versioning

- `proto_version` (bind, §2) covers transport + handshake + control framing.
- MCP `protocolVersion` (`initialize`) covers the tool layer.
- **Any breaking change to this doc bumps the relevant version and is logged in
  `COORDINATION.md`'s "Decisions locked" table.** A side that sees an unknown version
  refuses the bind rather than guessing.

---

*v0 drafted 2026-11-29 by the coordinator session. Not yet ratified by a HEXE
implementation. `fake-hexe` is the current reference until HEXE T1–T4 land.*
