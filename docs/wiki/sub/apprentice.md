# Apprentice — the caged local-LLM agent

> One of HEXE's [three core bets](../Home.md): a local-LLM agent that drives HEXE
> over MCP, **caged by code, not by prompt**. Part of the wiki; see the
> [Architecture](../01-Architecture.md) rules it rests on and the
> [Tutorials](../10-Tutorials.md) for driving it scope-caged.

## Purpose

An *optional* AI operator. The relationship is encoded in the name: it **assists**,
it is **supervised**, it does not hold the wand. HEXE is the MCP **server**; a
separate local LLM is the client; **the MCP tools ARE the graph actions** — the
agent is "just another operator pressing the same keys", not a privileged side
channel. Both tiers are built (M10 read-only, M11 scope-caged send).

The load-bearing claim is a security one: *"the Apprentice is caged by HEXE, not by
a system prompt."* This page is mostly about how that claim is made true in code.

## How it works

**The MCP server — hand-rolled** (`crates/hexe-core/src/apprentice/protocol.rs:1`).
JSON-RPC 2.0, newline-delimited framing, exactly `initialize` / `tools/list` /
`tools/call` / `ping` + the `initialized` notification. Hostile input (bad JSON,
an oversized line, unknown method, bad args) becomes a JSON-RPC error or an
`isError` tool result — **never a panic**. Vendored rather than a crate because the
surface is tiny and trivially clears the MSRV-1.88 + permissive-licence bar with no
client dependency.

**Transport — loopback-only, off by default, loud.** `EngineHandle::apprentice()`
(`crates/hexe-tui/src/engine/apprentice.rs`) binds a loopback TCP listener
(default `127.0.0.1:8072`) and **refuses any non-loopback address**; started only
by `apprentice.start`, stopped on shutdown. The window's title edge always shows
the tier (or `off`) and `local`.

**Tier 1 — five read-only tools, none target-touching**
(`crates/hexe-core/src/apprentice/tools.rs`): `query_history`, `get_entity`,
`list_insertion_points`, `add_note`, `cook_recipe`. An
`exposes_no_target_tool()` assertion proves none can emit a packet and that the
send tools are absent at Tier 1. The facade is implemented over the project's
history / graph / insertion / recipe stores — "just another operator".

**Retrieval, not ingestion.** Full history blows any context window, so every
result is a **bounded digest**: history rows capped at 50 (metadata only, no
bodies), neighbours/pivots capped, insertion points capped at 200. Raw
request/response bytes never cross the boundary. This is why the store/graph is
load-bearing.

**Quarantined, attributed notes** (`crates/hexe-core/src/apprentice/notes.rs`,
`NoteStore`): an `AgentNote` carries a **type-enforced** `source: Apprentice` and a
`status` that starts `Quarantined`. The agent can only write quarantined notes; the
operator accepts / discards / deletes them on the window's Note card — never mixed with the
operator's own per-row history comments.

**`cook_recipe` → a share string, never an apply.** The agent hands the operator a
`hexe:transmutation:v1:` token (`crates/hexe-core/src/recipe/share.rs:24`) to
import; it never applies the recipe itself. The window shows it as a Recipe card
(name, numbered steps, `<script>` run through the real engine, the shortened
share string and its length) with **Import** (asks once, naming
`recipes/<name>.toml` in the library next to `config.toml`; a taken name offers
the next free one, `-2`, `-3`, …), **Copy** (the whole share string) and **Open
in Transmuter** (only when every step is a Transmuter codec; it loads the chain
over the sample and runs nothing against a target). See
[Transmutations](transmuter.md).

### Tier 2 — the scope cage (M11)

**The in-code `ScopeCage`** (`crates/hexe-core/src/apprentice/cage.rs:92`) is the
whole point. It is a deterministic, **prompt-independent** request-layer gate over
the project `SharedScope`. It reads scope **strictly** (nothing is in scope without
an include rule) and returns `CageVerdict::Dropped(CageDrop::{OutOfScope, Excluded,
Unresolvable})` (`cage.rs:40`, `:63`) for anything not allowed; the caller must not
send on a drop. Three entry points: `check_request` (`:121`), `check_connect`
(`:130`), `check_url` per redirect hop (`:110`). Pure, no I/O, scope read fresh on
every call.

**Operator-vs-agent CONNECT split** (`ScopeMode`, re-exported at
`crates/hexe-core/src/scope/mod.rs:76`). This is the one place the two listeners
differ on an out-of-scope target, decided in code: `ScopeMode::Operator` keeps
today's blind tunnel pass-through (intended operator browsing UX);
`ScopeHooks::agent_cage` (`ScopeMode::AgentCage`) **refuses** an out-of-scope
CONNECT (never dialled or relayed) and **drops** an out-of-scope request,
independent of any pass-through toggle.

**Proven, not asserted.** `crates/hexe-core/tests/apprentice_cage.rs` runs both
paths against a live loopback sink: the operator tunnels, the agent refuses, and
the sink's accept counter stays at 0 while the in-scope CONNECT still establishes.

**The tier gate** (`crates/hexe-core/src/apprentice/tier.rs:12`): Tier 1 is the
default and ships the five read-only tools; `send_request` / `run_check` live in
`TIER2_TOOLS` and are only listed or dispatchable at `Tier::Send`, a deliberate
operator opt-in (`apprentice.start_tier2`). At Tier 1 a `tools/call` of a send tool
is an *unknown tool*, not a send.

**`send_request`** (`crates/hexe-tui/src/engine/apprentice.rs:653`): builds the
request from `{url, method, headers, body}` (rejecting CRLF / header injection),
**cages** it pre-send, holds a non-safe method for operator confirmation, re-cages
after the confirm, sends via the shared [send primitive](recast.md), and records
the row as `ToolSource::Apprentice` + `listener_port = 8081`
(`APPRENTICE_LISTENER_PORT`, `:65`) — attribution isolating agent traffic. Returns
a bounded digest (status, length, row id), never raw bytes. `run_check` runs one
check at one insertion point through the scope-attached `ScanRunner`.

**The mutation-confirm queue** (`ConfirmQueue`, `engine/apprentice.rs:209`) is the
agent's own intercept window. A state-changing request parks there awaiting the
operator's `approve_send` / `deny_send` and is **fail-closed**: a drop, eviction,
server stop or shutdown denies it, so a request never sends without an explicit yes.

**The window** (`crates/hexe-tui/src/apprentice/`, AP2; spec
[`docs/ux/apprentice.md`](../../ux/apprentice.md)): from 100 columns a framed
overlay in the bottom-right corner (68 × up to 20), under that a sheet above the
status line; the panes underneath stay readable (not dimmed). Top to bottom: the
title edge (tier chip `Tier 1 read-only` / `Tier 2 scope-caged send` and
`local`), the `about` line, the latest exchange (tool lines such as
`cook_recipe · ok`, then the **cards** HEXE builds from the typed handoffs:
Recipe, Note, Send, Check, Refusal), and the prompt line (it says prompts come
from your MCP client; the built-in driver is AP6). A pending send or check is
always shown topmost, with **Deny** the default and Approve acting on release.
Hiding the window (`Esc`), halting or quitting **denies every pending send**.
While hidden, the status line shows ` Apprentice ● T1 · 2 new `. Pure render +
hit-test over a stored `ApprenticeSnapshot` (rule 4). Keys: `apprentice.toggle`
(`Ctrl+Shift+A` / `Alt+Shift+A`), `apprentice.halt` (`Shift+F9`, `F21`), `i`
import, `c` copy, `o` Transmuter, `a` / `d` / `x` note accept / discard /
delete, `y` / `n` on the **focused** pending card only
([KEYBINDINGS](../../KEYBINDINGS.md)).

## Connecting a local LLM

The server is a hand-rolled **MCP** server speaking **JSON-RPC 2.0 as
newline-delimited JSON (ndjson)** over a **loopback TCP socket**, default
`127.0.0.1:8072` (`engine/apprentice.rs` `DEFAULT_PORT`). It is **not** stdio and
**not** HTTP/SSE, and a non-loopback bind is refused. It needs no API key — the
loopback bind *is* the trust boundary.

**1. Start the server in HEXE.** Open a project, then open the window
(`Ctrl+Shift+A`) and press **`[ Start ]`** for Tier 1 (read-only —
`apprentice.start`), or run **Start the Apprentice (Tier 2, scope-caged send)**
from the palette (`apprentice.start_tier2`, never one key). The window then reads
`Listening on 127.0.0.1:8072 · Tier 1 read-only`.

**2. Bridge stdio ↔ TCP.** Most MCP hosts launch a *command* and speak stdio to
it, so put a one-line `socat` bridge in between:

```bash
socat STDIO TCP:127.0.0.1:8072
```

**3. Point an MCP host that drives your local model at the bridge.** You need a
*host* that (a) runs your local model and (b) speaks MCP — e.g.
[`mcphost`](https://github.com/mark3labs/mcphost), LibreChat, or your own script
on an MCP SDK — with your model served by Ollama / llama.cpp / vLLM. The standard
`mcpServers` entry is:

```json
{
  "mcpServers": {
    "hexe": { "command": "socat", "args": ["STDIO", "TCP:127.0.0.1:8072"] }
  }
}
```

For example with `mcphost` and an Ollama model:

```bash
ollama serve &                       # your local model host
ollama pull qwen2.5:14b              # any tool-calling-capable local model
mcphost --model ollama:qwen2.5:14b --config ./hexe-mcp.json
```

A host that can open a **TCP** MCP transport directly can skip `socat` and dial
`127.0.0.1:8072` itself.

**4. What the model can do** depends on the tier it connected at:

| Tier | Tools listed | Target contact |
|---|---|---|
| **Tier 1** (Start) | `query_history`, `get_entity`, `list_insertion_points`, `add_note`, `cook_recipe` | **none** — pure retrieval + quarantined notes |
| **Tier 2** (Start Tier 2) | the above **plus** `send_request`, `run_check` | caged — out-of-scope dropped pre-send; a mutating method parks for your **Approve/Deny** on the window's Send card |

Tier 2 additionally needs an upstream client (a project with a live engine); a
mutating `send_request` **blocks** on operator confirmation (`y`/`n` on the
focused pending card) and fails closed on hide, halt, stop and shutdown. Notes the model writes are
**quarantined** until you Accept them, and `cook_recipe` returns a
`hexe:transmutation:v1:` string for *you* to import — the agent never applies it.

> **Pick a tool-calling model.** The tools are only useful to a model that can
> emit MCP tool calls (e.g. Qwen 2.5, Llama 3.1/3.3, Mistral-family instruct
> models). A model without function-calling will just chat.

## Design choices & rationale

- **Caged by code, not by prompt.** A system prompt is advice an LLM can be talked
  out of; `ScopeCage` is a deterministic gate every send path already passes
  through. Scope enforcement lives *below* the agent, so no jailbreak reaches the
  wire. This is the difference between a demo and a tool you point at a client's
  staging host.
- **Local-LLM-first.** Engagement traffic is creds / PII / client secrets under
  NDA. The transport is loopback-only and opt-in; cloud is a loud, deliberate
  choice. *"Your pentest data never leaves your box."*
- **Isolation by attribution.** A separate confirm queue, the `listener_port =
  8081` tag and `ToolSource::Apprentice` keep agent traffic auditable and
  diffable without a second proxy listener — the isolation the spec wants, at the
  layer that actually carries it.
- **Retrieval over ingestion** keeps the context window intact *and* keeps the
  agent on the same query surface the operator uses — it cannot see anything the
  graph would not show you.
- **Quarantine everything the agent emits.** Notes are provisional until a human
  accepts them, so the agent can be wrong cheaply.
- **Trust ladder.** Tier 1 ships first: almost all the value (tech-stack ID, attack
  suggestions, cooked recipes) with zero target contact, earning trust before a
  single packet. Tier 2's sends are caged *and* mutation-confirmed.

## Use cases

- **Read-only analyst (Tier 1):** point a local model at the engagement; ask it to
  summarise what hosts and parameters history has seen, identify the tech stack,
  enumerate insertion points on a request, or cook a transmutation recipe you then
  import — all without touching the target.
- **Scope-caged recon (Tier 2):** let the agent send *safe-method* probes it
  proposes; out-of-scope ones are dropped before they leave the box, mutations wait
  in the window for your yes.
- **Auditable AI assistance:** every agent row is tagged `source = apprentice` /
  port 8081, so you can diff what the agent did against your own traffic after the
  fact.

## See also

- [Home](../Home.md) · [Architecture](../01-Architecture.md) (the engine ⟂ TUI
  boundary and the `SharedScope` the cage reads) · [Tutorials](../10-Tutorials.md)
  (driving the Apprentice scope-caged)
- Siblings: [Recast & send plans](recast.md) (the send primitive `send_request`
  rides), [Transmutations & Cauldron](transmuter.md) (`cook_recipe` share strings),
  [Scanner](scanner.md) (`run_check`), [Scope, net & certificates](scope-net-cert.md),
  [Transaction store](store.md), [Entity graph](graph.md)
- Reference: [`docs/audit/reference/apprentice.md`](../../audit/reference/apprentice.md),
  [`docs/hexe-spec.md`](../../hexe-spec.md) §11
