# Audit slice E — Apprentice (§11), Vision (§1), Lexicon & Open Questions (§12)

Scope: code vs `docs/hexe-spec.md` §11, §1, §12. Read-only; no builds/commits.
Searches run: `mcp`, `apprentice`, `llm`/`language model`, `8081`, lexicon term
modules/symbols. Result anchors cited as `path:line`/symbol, else **UNVERIFIED**.

Headline: **zero MCP/LLM/Apprentice code exists.** `grep -rniE "mcp|apprentice"`
over `crates/**/*.rs` → **0 matches**; `llm`/`language model` → **0 matches**;
`8081` → **1 match, a scope unit test** (`crates/hexe-core/src/scope/tests.rs:200`,
asserting port 8081 is *not* matched — unrelated to any agent port). The spec's
"separate port 8081" for the agent is nowhere in code.

---

## §11 — Apprentice (MCP + separate local LLM)

| Feature | Spec § | Status | Code references | Notes/divergences |
|---|---|---|---|---|
| HEXE as MCP **server** | §11 | Missing | none; `grep mcp` = 0 matches across `crates/` | No server, transport, or tool registry. |
| Local-LLM **client** | §11 | Missing | none; `grep llm`/`language model` = 0 | No model client, prompt, or inference path. |
| MCP tools = graph actions (`query_history`, `get_entity`, `list_insertion_points`, `run_check`, `send_request`, `add_note`, `cook_recipe`) | §11 | Missing | none of these symbols exist in `crates/` | Underlying *operations* exist as engine commands/actions (history query, insertion discovery, scan checks, Recast send, recipes) but none are exposed as MCP tools. |
| Non-negotiable 1: local-LLM-first, cloud opt-in & loud | §11 | Missing | none | No LLM wiring at all. |
| Non-negotiable 2: isolation (separate connection / intercept window / **port 8081** / distinct attributed agent-notes layer; quarantine-until-reviewed) | §11 | Missing | `8081` only in `scope/tests.rs:200` (negative test) | Proxy has **one** listener; it does **not** distinguish operator vs a second agent port — see below. No agent-notes layer. |
| Non-negotiable 3: scope-only mode enforced **deterministically at request layer in code** (host/port/path allowlist; drop out-of-scope before send) | §11 | Missing (as an Apprentice cage); request-layer scope enforcement exists **generally** | `crates/hexe-core/src/scope/mod.rs` (`Scope::is_in_scope`, `target_status`, `connect_status`); Recast `OutOfScope` refusal `recast/template.rs:844`; Ritual scope gate `ritual/runner.rs:520,548`; proxy decides scope from authority `proxy/session.rs:744` | The deterministic-in-code allowlist primitive exists and is already wired into send paths (Recast refuses out-of-scope templates; Ritual needs confirm; tools vetted per host). But there is **no agent** to cage, and proxy "out of scope" for CONNECT means *blind raw tunnel pass-through* (`session.rs:817`), not drop. See slice covering `scope/`. |
| Non-negotiable 4: retrieval-not-ingestion (agent queries graph, never raw bytes) | §11 | Missing | none | No agent; history/FTS query API exists (other slice) but not exposed to one. |
| Trust Tier 1 (read-only analyst) | §11 | Missing | none | — |
| Trust Tier 2 (send requests, scope-caged, human-confirm mutations) | §11 | Missing | none | — |

**Does the proxy distinguish operator vs a second port?** **No.** One listener;
no second/agent port in code (`8081` appears only as a negative scope test).

**Does request-layer scope enforcement exist for caging?** **Yes, the mechanism
exists** (`scope/mod.rs`, pure in-code allowlist of host/port/path, wired into
Recast/Ritual/tools/proxy), but it is the operator's scope, not an Apprentice cage.

**Any MCP/agent code at all?** **No** — confirmed by the zero-match greps above.

---

## §1 — Vision & Positioning (strategy, N/A-code)

Not implementable code; recorded as **N/A-code**. Which bets/differentiators have
*any* code footing (details belong to the named slices, not this one):

| Item | Spec § | Status | Code references | Notes |
|---|---|---|---|---|
| Vision/positioning prose | §1 | N/A-code | — | Strategy statement; nothing to verify. |
| Core bet 1 — entity graph (engagement-wide pivot) | §1 | N/A-code (has footing) | history/project store exists (see storage/graph slice) | Spec §2 calls the graph a *view* over the transaction store; verify in that slice. |
| Core bet 2 — scanner via insertion mode + check/matcher/transmutation | §1 | N/A-code (has footing) | `insertion/mod.rs`, `plugin/scanner.rs` (`CheckMeta`, `PassiveCheck`), `transmuter/` | See scanner/insertion slice. |
| Core bet 3 — Apprentice | §1 | N/A-code (**no footing**) | none | See §11 above — entirely absent. |
| Differentiator — Oracle (self-hosted OAST) | §1 | N/A-code (has footing) | `oast/`, `ritual/oracle.rs`, `tools/oracle/` | See OAST/Oracle slice. |
| Differentiator — Canary (cross-surface tracking) | §1 | N/A-code (**no footing**) | only test-string names in `tests/l11_session.rs` | No Canary feature module; see Canary slice. |
| Differentiator — plaintext/git engagement format | §1 | N/A-code (has footing) | `project/` TOML/JSON files; `scope/json.rs` | See project/format slice. |
| Differentiator — Coven (collab) | §1 | N/A-code (partial footing) | `creds/model.rs:256` `CovenCredentialRef`; `redact.rs:3` | Planned (Phase CO); only credential-reference scaffolding exists. |

---

## §12 — Lexicon (does the NAME exist in code; does meaning match?)

| Term (spec meaning) | Spec § | Status | Code references | Notes/divergences |
|---|---|---|---|---|
| **scanner** (scan engine) | §12 | Partial | `tools/scanner.rs`, `plugin/scanner.rs`, `actions/scan.rs` | Name present; plugin boundary + passive checks exist. Full scan engine maturity = other slice. |
| **insertion mode** (Ctrl-reveal of attack points) | §12 | Implemented (name+model) | `insertion/mod.rs` (`InsertionPoint`, `discover`, `from_selection` = `ctrl+i`) | Matches spec meaning; shared by Ritual+Scanner (rule 7). |
| **payload library** (shareable collection of checks/payloads) | §12 | Partial | `ritual/payload.rs`, `oast/payload.rs` | "payload" exists; a shareable *library* of checks/payloads not evidenced here. **UNVERIFIED** as a library. |
| **Transmutations** (input-transform tab; recipes = chains) | §12 | Implemented (name) | `transmuter/` (`b64.rs`, `unicode.rs`, `html.rs`); recipes via `ops`/Cauldron (CLAUDE.md) | Name = Transmuter (witch rename); meaning matches. |
| **Recast** (re-send requests; bound-tab sends) | §12 | Implemented (name) | `recast/` (`template.rs`, `persist.rs`), `tools::recast` | Meaning matches (`CastRequest`). |
| **Oracle** (self-hosted OAST) | §12 | Implemented (name) | `ritual/oracle.rs`, `tools/oracle/table.rs`, `oast/` | Meaning matches; OAST kept generic under `oast`. |
| **Canary** (cross-surface token reflection) | §12 | Missing | only `CANARY_SID`/`CANARY_TOK` test literals in `tests/l11_session.rs:33` | No feature module/type named Canary. |
| **Apprentice** (local-LLM agent over MCP) | §12 | Missing | none | 0 matches. |
| **Coven** (collaboration) | §12 | Partial (name) | `creds/model.rs:275` `CovenCredentialRef`; config `[coven]` (CLAUDE.md) | Planned; only cred-ref/redact scaffolding, no collab engine. |
| **matcher** (internal detection primitive) | §12 | Divergent | `intercept/rules.rs:274` `enum Matcher`; `scope/host.rs:409` "matcher"; scanner has **no** detection `Matcher` | **DIVERGENT:** the name `Matcher` exists, but for intercept-rule and scope host matching — **not** the scanner's detection-contract matcher the spec defines (§5). The load-bearing detection primitive is not yet a named type. |
| **send plan** (shared send-strategy primitive, Recast+scanner) | §12 | Missing | `grep send_plan`/`SendPlan` = 0 matches | No `SendPlan` type; insertion/template building exists but no factored send-plan primitive. |
| **check** (`{context, payloads, transmutation, matcher}`) | §12 | Partial | `plugin/scanner.rs:33` `CheckMeta`; `PassiveCheck` trait (`demo.rs`, `rhai_bridge.rs`) | Name present via passive-check plugin API; the full 4-field check record (with matcher) not evidenced as a type. |

### §12 Open questions / pending decisions (NOT decided — markers preserved)

| Item | Spec § | Status | Code references | Notes/divergences |
|---|---|---|---|---|
| Matcher evidence / hit-record format **[open]** | §12 | Missing | none (no `SendPlan`/hit-record/evidence type found) | **[open]** — spec flags as "highest-leverage next spec item"; must cover single pair + parallel response-set; shared by findings/Canary/Apprentice. Not designed in code. |
| Transaction → graph view-layer derivation **[open]** | §12 | Missing | none evidenced in this slice | **[open]** — node/edge derivation rules over the store; verify in storage/graph slice. |
| Sequence `teardown` / state cleanup **[v2]** | §12 | Missing | none | **[v2]** — deferred; do not treat as decided. |
| Reverse-canary deep-scan scope **[v2]** | §12 | Missing | none | **[v2]** — deferred; depends on absent Canary feature. |

---

### Verification notes
- §11 absence confirmed by: `grep -rniE "mcp\|apprentice"` = 0; `grep -rniE "\bllm\b\|language model"` = 0; `grep -rnE "8081"` = 1 (negative scope test, `scope/tests.rs:200`).
- Scope enforcement primitive is real and in-code (`scope/mod.rs`), already gating Recast/Ritual/tools/proxy — but there is no agent/second-port cage per §11.
- Lexicon names present: scanner, insertion (mode), transmuter, recast, oracle, oast, payload, check (as `CheckMeta`/`PassiveCheck`), Matcher (divergent context), Coven (cred-ref only). Absent: Apprentice, Canary (feature), send plan.
