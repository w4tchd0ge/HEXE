# Apprentice — local-LLM agent over MCP (reference)

*HEXE audit Phase 2 · spec §11 (cross-refs §2–3 store, §4 graph, §5 checks, §8 Recast) · as of 2026-11-14*

> **Status: Tier 1 BUILT (M10) and Tier 2 BUILT (M11, 2026-11-15).** The
> read-only analyst exists: `hexe_core::apprentice` (`protocol`/`tools`/
> `notes`) is a hand-rolled MCP server over a thin request/response facade on
> `EngineHandle` (D0.3), bound in `hexe-tui`'s `engine::apprentice`; a right-hand
> review **drawer** lives in `crate::apprentice`. **Tier 2 (scope-caged send)**
> now adds the deterministic in-code `ScopeCage`, the operator-vs-agent CONNECT
> policy (`ScopeMode`), the `send_request`/`run_check` tools behind an explicit
> tier opt-in, mutation-confirm, and `ToolSource::Apprentice` + `listener_port =
> 8081` attribution. See "Built (M10)" and "Built (M11)" below.
>
> Original audit baseline (pre-M10): *entirely NEW-PER-SPEC; zero MCP/LLM/
> Apprentice code; one proxy listener; no `apprentice` source value.* F1 since
> added `ToolSource::Apprentice` + a `listener_port` column, and M10 the server,
> tools, notes and drawer.

---

## 0. Built (M10, Tier 1) **[EXISTS]**

- **MCP server — hand-rolled** (`hexe_core::apprentice::protocol`): JSON-RPC 2.0,
  `initialize` / `tools/list` / `tools/call` / `ping` + the `initialized`
  notification, newline-delimited framing (stdio or loopback socket). Chosen over
  a crate because the surface is tiny and a vendored server trivially meets the
  MSRV-1.88 + permissive-licence bar with no client dependency. Hostile input
  (bad JSON, oversized line ≥1 MiB, unknown method, bad args) → a JSON-RPC error
  or an `isError` tool result, **never a panic**.
- **Transport — local-only, off by default, opt-in and loud**
  (`hexe-tui engine::apprentice`): `EngineHandle::apprentice().start(addr)` binds a
  **loopback** TCP listener (default `127.0.0.1:8072`) and **refuses any
  non-loopback address**; started only by `apprentice.start`, stopped on engine
  shutdown. The drawer header always shows the connection state and the
  local-only banner.
- **Read-only tool set — exactly five, none target-touching**
  (`apprentice::tools::TOOLS`): `query_history`, `get_entity`,
  `list_insertion_points`, `add_note`, `cook_recipe`. `exposes_no_target_tool()`
  asserts none can emit a packet and that `send_request` / `run_check` are absent
  (Tier 2 / M11). The facade `ApprenticeTools` is implemented over the project's
  history / graph / insertion / recipe stores (D0.3 — "just another operator").
- **Retrieval, not ingestion:** every result is a bounded digest — history rows
  capped at 50 (metadata only, no bodies), graph neighbours/pivots capped,
  insertion points capped at 200. Raw request/response bytes never cross.
- **Quarantined, attributed agent notes** (`apprentice::notes::NoteStore`,
  in-memory + JSONL, diffable/deletable): `AgentNote { source: Apprentice
  (type-enforced), status: Quarantined → Accepted/Discarded }`, distinct from the
  operator's per-row history comment. The agent can only write quarantined notes;
  the operator accepts/discards/deletes them in the drawer.
- **`cook_recipe` → `hexe:transmutation:v1:` share string** (new `recipe::share`,
  gzip→base64→typed-prefix like `scanner::share`): the agent hands the operator a
  token to import — it never applies the recipe.
- **Drawer** (`crate::apprentice`, `Overlay::Apprentice`, `Context::Apprentice`,
  `Action::Apprentice(ApprenticeCmd)`, `Category::Apprentice`): right-hand dock
  (40%, full-screen <100 cols or zoomed) with connection state, the tool-call
  activity log and the quarantined notes with accept/discard/delete. Pure render +
  hit-test over a stored `ApprenticeSnapshot` refreshed on the coalescing
  `EngineNotice::Apprentice`. Keys `apprentice.toggle` (`ctrl+shift+a` /
  `alt+shift+a`), `apprentice.halt` (`shift+f9`).

---

## 0b. Built (M11, Tier 2 — scope-caged send) **[EXISTS]**

- **The in-code scope cage** (`hexe_core::apprentice::cage::ScopeCage`): a
  deterministic, **prompt-independent** request-layer gate over the project
  `SharedScope`. It reads scope **strictly** (`Scope::is_in_scope` /
  `url_status` / `connect_status` — nothing in scope without an include rule)
  and returns `CageVerdict::Dropped(CageDrop::{OutOfScope,Excluded,Unresolvable})`
  for anything not allowed; the caller must not send on a drop. `check_request`
  (target+path), `check_connect` (CONNECT), `check_url` (per redirect hop).
  Pure, no I/O, scope read fresh each call. *This is the claim made true in code:
  "the Apprentice is caged by HEXE, not by a system prompt."*
- **Operator-vs-agent CONNECT policy** (`scope::ScopeHooks` + `ScopeMode`): the
  one place the two listeners differ on an out-of-scope target, decided in code.
  `ScopeMode::Operator` (default, `ScopeHooks::new`) keeps today's blind tunnel
  for an out-of-scope CONNECT (intended operator browsing UX — unchanged).
  `ScopeHooks::agent_cage` (`ScopeMode::AgentCage`) **refuses** an out-of-scope
  CONNECT (never dialled or relayed) and **drops** an out-of-scope request,
  independent of the pass-through toggle. Proven against a live loopback sink in
  `crates/hexe-core/tests/apprentice_cage.rs` (operator tunnels, agent refuses,
  accept counter stays 0; the in-scope CONNECT is established on the agent path).
- **Tier gate** (`apprentice::tier::Tier`, `tools::{TIER2_TOOLS,tools_for,
  tool_in_tier,list_tools,call_tool}`): Tier 1 is the default and ships the five
  read-only tools; `send_request`/`run_check` live in `TIER2_TOOLS` and are only
  listed or dispatchable at `Tier::Send`, a deliberate operator opt-in
  (`apprentice.start_tier2`). At Tier 1 a `tools/call` of a send tool is an
  unknown tool, not a send.
- **`send_request`** (`engine::apprentice::EngineApprenticeTools::send_request`):
  builds the request from `{url,method,headers,body}` (rejecting CRLF / header
  injection, owning `Host`/framing), **cages** it (drop out-of-scope pre-send),
  holds a non-safe method (`is_mutating_method`: anything but GET/HEAD/OPTIONS/
  TRACE) for operator confirmation, re-cages after the confirm, sends via the F2
  `SendEngine`, and records the row as `ToolSource::Apprentice` + `listener_port
  = 8081` + `origin_ref = apprentice/send:N`. Returns a bounded digest (status,
  length, row id) — never raw bytes.
- **`run_check`**: runs one check at one insertion point on a stored request
  through the **scope-attached** `ScanRunner` (cage pre-check + the runner's own
  per-probe gate; `debug_assert!(has_scope())`). A check against a state-changing
  request confirms first. Bounded `CheckOutcome` (verdict, count, optional issue).
- **Mutation-confirm queue** (`engine::apprentice::ConfirmQueue`): the agent's
  own intercept window. A pending state-changing request parks here awaiting the
  operator's `approve_send`/`deny_send`; **fail-closed** — a drop, eviction,
  server stop or engine shutdown denies it, so a request never sends without an
  explicit yes. Surfaced in the drawer's snapshot as `PendingConfirmView`.
- **Drawer (Tier 2)**: the header shows the running tier (`Tier::label`); a
  "Pending sends" section lists each confirm with Approve/Deny buttons; Tier-2
  activity (dropped / awaiting / approved / sent / denied) lands in the log.
  Keys `apprentice.send_approve` (`y`) / `apprentice.send_deny` (`n`) act on the
  first pending; mouse buttons carry the index.

**Deferred:** a literal long-lived proxy *listener socket* on 8081 (agent tool
traffic rides the F2 send primitive, not a proxy; the `listener_port` tag and the
separate confirm queue provide isolation/attribution, and the CONNECT policy is
proven at the proxy layer); `run_check` probes are `ToolSource::Scanner` with an
`apprentice-check-*` origin_ref; a policy knob to confirm read-ish (safe-method)
sends (default: cage + attribution, no confirm).

---

This document records the §11 **contract** and the **one piece of real substrate** it
depends on — the request-layer scope enforcement in `scope/` — so the cage is
actionable. Everything is specified design unless marked **[EXISTS]**.

---

## 1. Shape

An optional AI operator. **HEXE is the MCP server; a separate local LLM is the
client; the MCP tools ARE the graph actions.** The agent is *"just another operator
pressing the same keys"* — it drives HEXE through the same operations the TUI uses,
not a privileged side channel.

Name encodes the relationship: it **assists**, it is **supervised**, it does not hold
the wand.

---

## 2. The MCP tool set **[NEW-PER-SPEC]**

The same API surface the TUI drives, exposed over MCP:

| MCP tool | Graph action it is | Backing operation today **[EXISTS]** (not exposed) |
|---|---|---|
| `query_history` | search/summarise the transaction store | FTS/query layer `history/query.rs`, `HistoryStore` (`history/store.rs`) |
| `get_entity` | fetch one node (host/param/cookie/JWT/finding/…) | fragments only — `sitemap/mod.rs`, `insertion/mod.rs`, `findings/model.rs`; no unified node type (§4 graph is Missing) |
| `list_insertion_points` | enumerate attack points on a request | `insertion/mod.rs` (`InsertionPoint`, `discover`) |
| `run_check` | run a scanner check | **no check/matcher engine** (`tools/scanner.rs` stub, `plugin/scanner.rs` reserved) |
| `send_request` | send via the shared send primitive | Recast `recast/engine.rs` / Ritual `ritual/runner.rs` (no factored send-plan yet) |
| `add_note` | attach a note to a node | per-row `comment` (`history/store.rs:315`) / findings notes |
| `cook_recipe` | build/apply a transmutation recipe | `recipe/{mod.rs,run.rs}`, `transmuter/` |

**Key point:** the underlying *operations* mostly exist as engine commands/actions,
but **none is exposed as an MCP tool**, and two of them (`run_check`, a unified
`get_entity` graph node) have no engine behind them yet (scanner + entity graph are
unbuilt — see audit slices A and D).

→ **Cross-link (Apprentice ↔ graph, §4).** The MCP tools are *defined as* graph
actions: pivot/enumerate/act on nodes. The entity graph itself is **Missing** (no
node/edge type; only Sitemap is a real derived view). So Apprentice tools presuppose a
graph layer that the spec calls "a view over the store" but that does not yet exist.

---

## 3. Non-negotiables (security instincts) **[NEW-PER-SPEC]**

### 3.1 Local-LLM-first
Engagement traffic is creds/PII/client secrets under NDA. Cloud is opt-in and **loud**.
*"Your pentest data never leaves your box."* No LLM wiring of any kind exists.

### 3.2 Isolation
Separate connection, separate intercept window, separate **port 8081**. Agent notes
stored as a **distinct, clearly-attributed, diffable/deletable layer** — never mixed
with operator notes. Everything the agent emits is **quarantined-until-reviewed**.

→ **Cross-link (Apprentice ↔ storage, §2–3).** The store is designed to keep agent
traffic auditable: a transaction row carries `source = apprentice` and `port = 8081`
(operator = 8080). **Gap [EXISTS/divergent]**: the `source` column exists
(`ToolSource`, `history/mod.rs:85`) but has **no `apprentice` value**; the `port`
column (`history/schema.rs:39`) stores the **target/destination** port, **not** the
operator-vs-agent listener port the spec means. So the audit axis the spec relies on
is not captured by any column today, and there is no second (agent) proxy listener.

### 3.3 Scope-only mode — DETERMINISTIC request-layer cage
*"An allowlist of host/port/path in code. The agent proposes a request; HEXE drops
anything out of scope before it leaves the box. **Never enforce scope with the
prompt.** The Apprentice is caged by HEXE, not by a system prompt."*

→ **Cross-link (Apprentice ↔ scope, the real caging mechanism). [EXISTS].** The
deterministic in-code allowlist primitive is built and already wired into every send
path — it is the operator's scope today, and it is exactly the mechanism the
Apprentice cage would reuse:

- `crates/hexe-core/src/scope/mod.rs` — `Scope` = ordered `include`/`exclude`
  `ScopeRule`s over protocol/host/port/path (exclude wins). Pure, no I/O.
  - `Scope::is_in_scope(&UrlParts)` (`:289`) — **strict**: nothing is in scope
    without an include rule (this is the scanner/agent reading, not the permissive
    "everything" reading).
  - `Scope::target_status` (`:459`), `host_status` (`:391`),
    `connect_status`/`connect_in_scope` (`:424`/`:443`), `range_status` (`:473` CIDR).
  - `ScopeStatus { InScope | OutOfScope | Excluded }` (`:149`).
  - `SharedScope` (`:619`) — the `Arc<RwLock<Arc<Scope>>>` the whole app shares.
- Already enforced on send paths (the pattern the agent cage copies):
  - Recast refuses an out-of-scope template: `TemplateError::OutOfScope`
    (`recast/template.rs:844`).
  - Ritual gates on scope before firing (`ritual/runner.rs:385` and the scope gate it
    documents).
  - Proxy decides scope from the authority before any byte
    (`proxy/session.rs:744`). **Caveat**: for an out-of-scope `CONNECT`, the proxy
    currently does a **blind raw tunnel pass-through** (`session.rs:817`), **not** a
    drop — so an Apprentice cage must *drop*, which is a different policy than the
    proxy's tunnel default.

**So the caging primitive is real and in-code; what is absent is (a) an agent to
cage and (b) a distinct Apprentice-scope allowlist wired as "drop before send" on the
agent's own path.**

### 3.4 Retrieval, not ingestion
Full history blows any context window; the agent **queries the graph**
(search/summarise tools), never eats raw bytes. The FTS/query API exists
(`history/query.rs`, trigram FTS5 over url/host/heads, `history/schema.rs:69`) but is
not exposed to any agent. This is why the store/graph is load-bearing (§2).

---

## 4. Trust ladder **[NEW-PER-SPEC]**

- **Tier 1 — read-only analyst.** Reads history, IDs the tech stack, suggests attack
  vectors, writes scripts from history, cooks recipes and hands them back as base64 for
  *you* to import. **Touches the target zero times.** Ships first — almost all value,
  almost no risk; earns trust before it ever sends a packet.
- **Tier 2 — can send requests**, scope-caged (§3.3), human-confirms mutations.

Neither tier exists in code.

---

## 5. Dependency edges (for dependencies.md)

- **Apprentice → scope cage** — deterministic in-code allowlist drops out-of-scope
  agent requests before send. Primitive **[EXISTS]** (`scope/mod.rs`,
  `SharedScope`, already gating Recast/Ritual/proxy); agent path + drop-policy
  **[NEW-PER-SPEC]**.
- **Apprentice → storage (retrieval)** — queries the one transaction store via the
  FTS/query layer; writes rows as `source = apprentice`, `port = 8081`. Query layer &
  `source` column **[EXISTS]**; `apprentice` source value, agent listener port, and
  the exposure **[NEW-PER-SPEC]**.
- **Apprentice → entity graph (§4)** — every MCP tool is a graph action
  (`get_entity`, `list_insertion_points`, pivots). Graph layer **Missing** (only
  Sitemap is a real view); tools **[NEW-PER-SPEC]**.
- **Apprentice → shared send primitive (§6/§8)** — `send_request` / `run_check` ride
  the send-plan primitive Recast + scanner share. Send-plan type **Missing** (Recast
  & Ritual are separate engines sharing only `net::Client`); **[NEW-PER-SPEC]**.
- **Apprentice → MCP server + local-LLM client** — new transport, tool registry,
  inference path. **[NEW-PER-SPEC]** (0 matches).
- **Apprentice → Canary** — Apprentice traffic is one of the ALL-surfaces Canary
  spans (`source = apprentice`). **[NEW-PER-SPEC]** (both absent; see canary.md).
