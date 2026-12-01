# HEXE — Subsystem dependency graph & build order

Synthesized from the Phase 2 reference docs (`docs/reference/*.md`) and the Phase 1
inventory. Edges are the **real call/data dependencies** each reference lane reported,
cited there. This is the map the roadmap (`docs/roadmap.md`) is ordered by.

Legend: **[E]** exists in code · **[N]** new-per-spec · **[D]** divergent (code vs spec).

## Dependency edges (who needs whom)

```
transaction store (history) [E, but lineage-incomplete]
  ├─ entries+messages+FTS5, ToolSource tag           [E]  history/store.rs:202, schema.rs:26
  ├─ parent_id / origin_ref / session_id columns     [N]  ← edge substrate for the graph
  ├─ content-addressed/deduped blobs, uuid id        [N]
  └─ source=apprentice, listener-port audit col      [N]

send-plan primitive [N]  (only net::Client::send [E] is shared today)
  ├─ parallel+sync (single_packet/last_byte)         [N]  net/
  ├─ repeat+rate                                     [N]
  └─ modes: single / sequence.shared_conn / sequence.multi_conn / parallel.single_packet [N]
        ├── consumed by → recast (binding, 4 modes)  [N]
        └── consumed by → scanner sequence steps     [N]     ("build once, consume twice")

context taxonomy [D]  (flat InsertionKind [E] vs hierarchical dotted labels [N])
  ├─ pluggable insertion detectors                   [N]  (plugin iface exists: plugin/scanner.rs [E])
  └─ reused as rewrite addressing scheme             [N]

matcher engine [N]  evaluate(ctx)->Verdict
  ├─ calibration (baseline+controls)                 [N]
  ├─ matcher expression (mode/weights)               [N]
  ├─ time      → net::Client Timings                 [E, plumbed, unused for detection]
  ├─ callback  → oracle (OAST) ctx.oast[]            [oracle client E; wiring N]
  └─ evidence/hit-record format  [OPEN decision]     ← shared by findings, canary, apprentice

checks (single|sequence) [N]
  ├─ steps / source=insertion|template / detect.on   [N]  (nearest built: ritual/ positions+payloads [E])
  ├─ capture→rewrite {{name}}, cookie jar            [N]
  ├─ → send-plan                                     [N]
  ├─ → transmutations (recipes)                      [provider E / scanner consumer N]
  ├─ → insertion model                               [E, reused verbatim, arch rule 7]
  └─ → matcher engine                                [N]

scanner (engine + insertion mode UI) [N]  (tools/scanner.rs stub [E])
  ├─ → insertion model                               [E]
  ├─ → context taxonomy (dropdown join)              [N/D]
  ├─ → checks + matchers                             [N]
  └─ → storage origin_ref (probe provenance)         [source enum E; origin_ref col N]

transmutations & recipes [E, partial]
  ├─ Transform/Chain + 5 ops + Cauldron registry     [E]  transmuter/, recipe/, ops/
  ├─ missing ops + stochastic-case+seed              [N]
  ├─ TOML [[steps]] format                           [D vs JSON operations[]]
  ├─ hexe:transmutation:v1: / hexe:check:v1: share   [N]
  └─ NO TUI surface for the recipe engine            [N]  ← quick win

recast [E single-cast only]
  ├─ single cast (Repeater)                          [E]  recast/engine.rs:302
  ├─ → storage (source=recast)                       [E]
  ├─ → send-plan (binding, 4 modes)                  [N, blocking §8]
  └─ capture/rewrite between bound tabs == check step engine minus payloads/detect [N]

oracle (OAST) [E client]
  ├─ interactsh client + correlation + poll/store+UI [E]  oast/, key.rs:26 (hexe-oast-correlation-v1)
  ├─ self-hosted hexe-oracle DNS+HTTP server (K3)    [N]
  └─ correlation ties to Ritual request/point only; scanner-check tie [N]

canary [N]  (no module/token/aho-corasick dep)
  ├─ → storage insert hook                           [substrate E: history/store.rs:202]
  ├─ → transmutations (match-set chains)             [engine E]
  ├─ → aho-corasick (indexed, one automaton/insert)  [N dep]
  ├─ retroactive scan + promote                      [N]
  └─ → oracle (token = OAST payload, optional)       [N]

entity graph & pivot [N]  (only sitemap is a real view [E])
  ├─ → storage.entries + NEW lineage columns         [query E; edge cols N — BLOCKER]
  ├─ → AssetStore (hxas) node ingestion              [E, but separate DB]
  ├─ nodes/edges types, pivot, reverse-enrichment    [N]
  └─ → scope engine (orchestration/cage)             [E]

apprentice (MCP + local LLM) [N]  (zero code; one proxy listener)
  ├─ → graph (MCP tools ARE graph actions)           [N]
  ├─ → scope cage (deterministic request-layer)      [E: scope/mod.rs:289; agent drop-path N]
  │     ⚠ out-of-scope CONNECT today = blind tunnel pass-through (session.rs:817), NOT drop
  ├─ → storage retrieval (source=apprentice, :8081)  [query layer E; both values N]
  └─ → send-plan                                     [N]

tui  → engine (EngineHandle method calls + EngineNotice) → every core subsystem
  └─ [D] CLAUDE.md rule 1 names a `Command` mpsc enum that does NOT exist (EngineHandle instead)
```

## Foundations that unblock many features (build these first)

| # | Foundation | Unblocks | Status |
|---|---|---|---|
| F1 | **Transaction store v2** — add `parent_id`/`origin_ref`/`session_id`, content-addressed blob dedupe, uuid id, `apprentice` source + listener-port col; converge the 4 DBs toward one-store semantics | entity graph, canary, apprentice retrieval, scanner/recast provenance, lineage | [N] over [E] store |
| F2 | **Send-plan primitive** — `parallel`+`sync` / `repeat`+`rate` + the 4 modes over `net::Client`, implemented once | Recast binding/4-modes, scanner sequences, races | [N] |
| F3 | **Hierarchical context taxonomy + pluggable insertion detectors** (replace flat `InsertionKind`) | insertion-mode UI, checks∩context dropdown, rewrite addressing | [D]→[N] |
| F4 | **Matcher evidence / hit-record format** *(spec [open] — must cover single pair AND parallel response-set)* | matchers, findings, canary, apprentice — the shared evidence spine | [OPEN decision] |

## Leaf/feature order (after foundations)

`matcher engine → checks (single→sequence) → scanner (insertion-mode UI + dropdown)
→ Canary (needs F1 + transmutations) → Oracle self-hosted server (K3) + callback matcher
→ entity graph view/pivot (needs F1) → Apprentice Tier-1 read-only (needs graph + F1 retrieval)
→ Apprentice Tier-2 send (needs scope agent-cage hardening + F2)`

## Blocking [open] / [v2] decisions (surface before the dependent milestone)
- **[open] matcher evidence/hit-record format** (F4) — blocks matchers/findings/canary/apprentice. Highest leverage.
- **[open] transaction→graph derivation rules** — blocks the graph view (needs F1 first).
- **[v2] sequence `teardown`** — defer; reserve the step slot only.
- **[v2] reverse-canary deep-scan** — defer; manual action, not insert-time.
- **Security pre-req for Apprentice Tier-2:** out-of-scope CONNECT is a blind tunnel pass-through today, not a drop — must become a hard drop before an agent is let near the send path.
