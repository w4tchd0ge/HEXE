# HEXE — Roadmap (spec → code)

Ordered by the dependency graph in `docs/audit/reference/dependencies.md` and the spec's
`[locked]/[open]/[v2]` markers. Inputs: `docs/hexe-spec.md`, `docs/audit/feature-inventory.md`,
`docs/audit/reference/*.md`, `docs/ux/{menu-layout,keybindings,workflows}.md`. Generated 2026-11-14.

**Reading it:** milestones go top-to-bottom in build order. **Foundations** (F-series) unblock
many features and come first. Each milestone lists goal · ordered tasks · inventory rows it
closes · reference docs touched · prerequisites. **[open]** decisions are called out as
*blocking questions* before the milestone that needs them; **[v2]** items are out of scope now.

---

## D0 — Decisions to settle BEFORE their milestones (blocking)

> **RESOLVED 2026-11-14** (see CLAUDE.md "Scanner design decisions" + spec §12 "Settled 2026-11-14"):
> **D0.1 matcher evidence format → the unified store-backed `HitRecord`** (F4/M4 unblocked).
> **D0.3 engine/MCP surface → facade over `EngineHandle`** (M10 unblocked; rule 1 corrected).
> Also settled: **matcher model = flat 6 matchers** (the 3-channel `Detector` design is superseded;
> term reverts to `matcher`), and **recipe format = TOML `[[steps]]`**.
> **RESOLVED 2026-11-15 — D0.2:** the graph is an **on-demand pure view** (no materialized graph
> table), derived over a **single converged store** — so the 3 DBs (hxhi/hxfi/hxas) are folded into
> one first (new prerequisite **F5**, below) before **M9**. See spec §12 "Settled 2026-11-15".
> **No blocking decisions remain.**

These were spec `[open]` items; a milestone that needs one cannot start until it's answered.

1. **Matcher evidence / hit-record format** `[open]` — must represent *both* a single
   request/response pair *and* a parallel response-set (`ctx.test[]` from parallel steps), and is
   shared by findings, Canary, and Apprentice. **Blocks F4 → M4/M5/M6/M7.** Highest leverage item
   in the whole plan. *(spec §6 "Wrinkles", §12.)*
2. **Transaction → entity-graph derivation rules** `[open]` — exact node/edge derivation over the
   store. **Blocks M9 (graph).** Needs F1 (lineage columns) decided first.
3. **Architecture reconciliation (not in spec, found in audit):** CLAUDE.md rule 1 names a
   `Command` mpsc enum that does not exist — the TUI↔engine surface is `EngineHandle` method calls +
   a coalescing `EngineNotice` channel (`engine/mod.rs:463`, repo-map §3a). The Apprentice MCP
   server has **no request/response surface** to bind to. **Decide before M10:** either update rule 1
   to describe reality and give the MCP server a thin request/response facade over `EngineHandle`,
   or build the `Command` surface. Also update CLAUDE.md so the doc stops asserting a phantom.

`[v2]` (explicitly out of scope now): sequence `teardown`/state-cleanup step (reserve the slot
only); reverse-Canary deep-scan (manual action, not insert-time).

---

## Foundations (build first — each unblocks several features)

### F1 — Transaction store v2 ✅ DONE (6d087f72; QA-hardened 588d41da)
- **Goal:** make the one store able to carry the graph's edges and the agent's audit trail.
- **Tasks (ordered):** (1) add `parent_id`, `origin_ref`, `session_id` columns + indexes to
  `entries` (history/schema.rs:26, store.rs:202); (2) content-addressed/deduped request/response
  blobs (hash → `messages`), migrate the inline-blob path (store.rs:383); (3) uuid id alongside the
  monotonic id; (4) add `apprentice` to `ToolSource` (history/mod.rs:85) and a listener-port audit
  column distinct from destination port; (5) decide convergence of the 4 DBs (hxhi/hxfi/hxas/hxoa)
  toward one-store semantics (at minimum: documented views; ideally findings/assets as views).
- **Closes:** inventory §2/§3 rows (content-addressed blobs, parent_id/origin_ref/session_id, uuid,
  apprentice source). **Touches:** reference/storage.md, graph.md. **Prereqs:** none (start here).

### F2 — Send-plan primitive ✅ DONE (cc9e4a5a; QA-hardened, rate-overflow panic fixed QA-1030)
- **Goal:** one send engine for Recast binding and scanner sequences.
- **Tasks:** (1) `SendPlan` type with the two orthogonal axes — `parallel`+`sync`
  (single_packet/last_byte) and `repeat`+`rate`; (2) the four modes (single, sequence.shared_conn,
  sequence.multi_conn, parallel.single_packet) over `net::Client` (net/); (3) single-packet/last-byte
  race sync; (4) a `step` type (source=insertion|template, capture→rewrite, cookie jar) factored so
  Recast and checks share it. Model after Ritual's existing concurrency/Delay/reuse_connections as a
  starting point but factor OUT of Ritual.
- **Closes:** §6 send-plan rows, §8 Recast four-modes/binding. **Touches:** reference/recast.md,
  checks.md, dependencies.md F2. **Prereqs:** none (can run parallel to F1).

### F3 — Hierarchical context taxonomy + pluggable detectors ✅ DONE (dae6d701)
- **Goal:** replace the flat 8-variant `InsertionKind` with the spec's dotted labels and make
  detectors pluggable, so the insertion dropdown and `rewrite` addressing become possible.
- **Tasks:** (1) hierarchical context labels (path.segment/full, param.name/value, body.form.*,
  body.json.key/value+json-path, body.xml.*, body.multipart.*, header.name/value :custom/:standard/
  header:Host, cookie.name/value) replacing/extending `InsertionKind` (insertion/mod.rs:40); (2)
  pluggable insertion-point detector trait reusing the plugin iface (plugin/scanner.rs reserved
  traits); (3) reuse the taxonomy as the `rewrite.point` addressing scheme.
- **Closes:** §5 taxonomy + pluggable-detector rows (Divergent→Implemented). **Touches:**
  reference/scanner.md, checks.md. **Prereqs:** none.

### F4 — Matcher evidence / hit-record format ✅ DECIDED (HitRecord; see D0 resolution) — build follows F1
- **Goal:** the shared evidence spine for matchers, findings, Canary, Apprentice.
- **Tasks:** (1) define the hit-record (single pair AND parallel response-set); (2) a Verdict type —
  reconcile spec §5's 6-matcher `{matched,confidence,evidence,matcher}` with the reviewed
  `docs/design/scanner.md` 3-channel Detector / 3-state verdict (they **diverge** — pick one; the
  user chose the Detector design 2026-11-10, so reconcile the 6 matchers as Detector inputs); (3)
  wire it into the findings evidence model (findings/model.rs).
- **Closes:** §5 Verdict/evidence rows, §12 [open] #1. **Touches:** reference/matchers.md, checks.md.
  **Prereqs:** D0.1.

---

## Feature milestones (after foundations)

### M4 — Matcher engine ✅ DONE (3e46f591)
- **Goal:** `evaluate(ctx)->Verdict` with calibration and matcher expressions.
- **Built:** `hexe_core::matcher` — `Matcher::evaluate(&MatchCtx)->Verdict`, the store-backed
  `HitRecord`, the six built-ins (reflect/signature/diff/time/callback/anomaly), `Calibration`
  (control-noise model), the `MatcherExpr` (any|all weighted blend + ranking), and matcher
  registration through `PluginRegistry::register_matcher` (same boundary as F3's insertion
  detectors). `time` wires to `net::Client Timings` (per-observation); `callback` consumes correlated
  `OastSignal`s built from `oast::Interaction`. **Deferred to M5/M6:** the `[[detect.of]]` TOML
  loader, sending controls/probes, OAST payload minting + correlation, the scan runner.
- **Tasks:** the six matchers (reflect/signature/diff/time/callback/anomaly); mandatory calibration
  (baseline + benign controls); matcher expression (mode any|all, weighted blend); wire `time` to the
  already-plumbed `net::Client Timings`; stub `callback` against the existing OAST client.
- **Closes:** §5 matcher rows. **Touches:** matchers.md. **Prereqs:** F3, F4.

### M5 — Checks (single → sequence) ✅ DONE (adf9cd31)
- **Goal:** the TOML check model and one execution path.
- **Built:** `hexe_core::scanner` — the `deny_unknown_fields` TOML loader (`Check::from_toml`,
  positioned errors) for `kind = single|sequence` (single compiles to a degenerate one-step
  `insertion` sequence), steps with `source`/`detect.on`, `[[detect.of]]` → a `MatcherExpr`,
  capture→rewrite, shared cookie jar, `{{payload.*}}`/`{{var}}` namespace, inline-or-`@file`
  payloads, an optional recipe chain, and `[check.run]` calibrate/control_samples/max_requests. The
  **one-path `ScanRunner`** consumes F2 (`SendEngine` runs the steps), M4 (matchers/expr/calibration/
  `HitRecord`), F3 (`build_request` point placement + a testable template mode), F1 (persist every
  exchange with `ToolSource::Scanner` + `origin_ref`) and findings (`Issue → FindingDraft`,
  `OriginKind::ScanIssue`). Calibration suppresses dynamic-junk FPs; required-capture-missing →
  `inconclusive`; `max_requests` caps; scope enforced per probe. Two built-in proof checks ship as
  TOML (reflected/signature-diff + time-blind). `hexe:check:v1:` gzip→base64 share string defined.
- **Tasks:** `kind = single|sequence` loader (single = degenerate one-step); steps with
  source/detect.on; capture→rewrite via the F3 taxonomy addressing; shared cookie jar; variable
  namespace; required-capture→inconclusive; calibration-cost trimming. Start with a couple of
  built-in single checks.
- **Deferred to M6:** the insertion-mode hover UI, the checks∩context dropdown, the scanner results
  tab, and the `ToolSource::Scanner` *producer* wiring (M5 is driven in tests by a local target +
  an explicit insertion point/template). Per-step races in a multi-step sequence and OAST
  minting/`callback` correlation (M8) also deferred.
- **Closes:** §6 rows. **Touches:** checks.md. **Prereqs:** F2 (send-plan), F3, M4.

### M6 — Scanner (insertion mode UI + scan runner) ✅ DONE (b8af787a; UX+QA fix round 971e8186)
- **Goal:** the hover→dropdown→quick-scan flow the spec leads with.
- **Built:** `Context::Insertion` reveal mode (F9 / `Alt+G`, or hover/click) on request panes
  (Recast + Proxy history detail via `ToolView::insertion_host`/`insertion_target`): the host editor
  paints `OverlayKind::Candidate { hot, marked }`, the app records one `HitTarget::Point` per visible
  cell-run (`Editor::point_cells`, the new byte-level hit region) and a legend naming the hot point's
  taxonomy label. The **checks∩context dropdown** is `scanner::CheckRegistry::checks_for(context)`
  (`contexts_match`) rendered as a `Menu` of "Quick scan for …" rows, severity-ordered. Selecting a
  row fires `EngineHandle::scan_quick` on a spawned task **with the project `SharedScope` ALWAYS
  attached** (`ScanRunner::with_scope`; `debug_assert!(has_scope())`) — an out-of-scope target is
  refused before any probe is sent. Progress streams back as `EngineNotice::Scan` (`Started` →
  optional `Issue` → `Ended`/`Rejected`) into the rebuilt **Scanner results tab** (`tools::scanner`:
  Scan tasks / Issues / Issue-detail viewer with the evidence overlay, navigable to the transaction).
  Probes persist as `ToolSource::Scanner` rows (the M5 runner's producer wiring). A third built-in
  check (`host-injection`, `header:Host` only) proves the join.
- **Deferred (follow-ups):** multi-point / scan-all, recipe suffix in the dropdown, Intercept-request
  reveal, scan filtering/sort, Ctrl-held-pointer latched reveal, project config-dir check loading.
- **Closes:** §5 insertion-mode + scanner-engine rows. **Touches:** scanner.md, ux/menu-layout.md,
  ux/keybindings.md (insertion = `F9` per the conflict analysis). **Prereqs:** F1, F3, M4, M5.

### M7 — Canary (cross-surface token tracking) ✅ DONE (19094988; hardened c164329c, QA-1111 DoS-cap)
- **Goal:** create a token, watch it surface everywhere, transmutation-aware.
- **Built:** `hexe_core::canary` — `Canary`/`CanaryId("cnry_…")`/`MatchForm` (a `transmuter::Chain`),
  the `defaults` preset, `CanaryEngine` with two-tier matching, and `canary.toml` persistence.
  **Tier 1**: every active canary×form variant compiles into **one `aho-corasick` automaton** (new
  dep) run over each inserted row's raw request+response bytes in one `O(blob length)` pass; rebuilt
  only on an active-set change, never per insert. The insert hook is a generic
  `history::InsertObserver` the store calls after commit outside the DB lock
  (`HistoryStore::set_insert_observer`). **Tier 2**: adding a form rebuilds the automaton and
  re-feeds existing blobs via `HistoryStore::for_each_message`; dedup makes the sweep idempotent
  (no re-sending). The Canary tab (`tools::canary`, new `ToolId::Canary` after Oracle) is the live
  workbench — token list, a toggle row of forms that re-filters the hit view instantly, a
  cross-surface hit table, and a hit-detail viewer; it reads `EngineHandle::canary()` and mutates
  through `canary_create/remove/set_active/rename/add_form`.
- **Closes:** §10 rows. **Touches:** canary.md, ux/menu-layout.md, ux/keybindings.md. **Prereqs:**
  F1 (insert hook + one-store), transmutations (exists). *(Reverse-Canary deep-scan and the
  Canary↔Oracle cross-link are [v2], not built.)*

### M8 — Oracle self-hosted server + callback matcher ✅ DONE (built 2026-11-21; merged to main 2026-11-22)
- **Goal:** the free self-hosted OAST differentiator end-to-end.
- **Built:** `crates/hexe-oracle` (binary `hexe-oracle`): authoritative DNS (UDP+TCP; A/AAAA/TXT/MX/
  CNAME/NS/SOA pointing at itself, every query logged with its type, REFUSED outside the zone, UDP
  answers ≤512 B), HTTP/HTTPS capture of the raw request, SMTP/SMTPS + STARTTLS capture of the
  transcript, a key-authenticated polling API (`/_oracle/v1`, verifier compared in constant time,
  optional access token), in-memory store with TTL and caps, per-IP rate and connection limits; all
  protocol pieces hand-rolled, bounded and fuzzed; no new crate. **No ACME client** (operator cert;
  certbot DNS-01 through the server's own TXT file). Client `hexe_core::oast::hexe_oracle`
  (`[oracle] backend = "hexe-oracle"`). Scanner hook: `{{oast.*}}` check variables, one payload per
  check × point × payload, correlation back by payload id into `callback`, interactions on the
  `Issue`, a miss stays inconclusive; built-in `oob-interaction` check. Docs: `docs/ORACLE.md` (K8).
  Loopback end-to-end test: DNS + HTTP + SMTP → core client → a scan whose target calls back.
- **Left:** K7's Settings health-check button; interactions survive a server restart only if polled
  (memory store); late hits after a scan's wait do not reopen the task.
- **Tasks:** the `hexe-oracle` DNS+HTTP interaction server (K3, new binary/crate) speaking the frozen
  `hexe-oast-correlation-v1` contract; wire the `callback` matcher (M4) to consume interactions and
  tie them to check+insertion point (today correlation ties to the Ritual request only).
- **Closes:** §9 server row, §5 callback matcher. **Touches:** oracle.md, matchers.md. **Prereqs:**
  M4. (OAST client already exists via interactsh.)

### F5 — Store convergence ✅ DONE (prerequisite for M9; D0.2)
- **Goal:** one store the graph can derive from — fold findings (`hxfi`) and assets/nmap/nxc (`hxas`)
  into the traffic DB (`hxhi`) so there is a single engagement DB file. (This is the convergence F1
  deferred; D0.2 scheduled it here.)
- **Built:** the traffic store **is** the one engagement DB — it additionally holds the findings and
  assets tables (physical merge, not views). `HistoryStore`/`FindingsStore`/`AssetStore` each open
  their own connection on the one file (WAL); **public APIs unchanged**, so the Findings tab,
  Target/Services, scanner Issue→Finding and the Logger keep working. History owns `user_version`;
  findings/assets keep their schema version in a shared `subsystem_schema(name, version)` table. The
  one cross-schema collision (`blobs`) is disambiguated as `findings_blobs`; no other table renamed.
  A pre-F5 project with separate `findings.sqlite`/`assets.sqlite` is absorbed **once, losslessly**
  (`absorb_legacy`: ATTACH + verbatim row copy, ids/relationships intact, blob bytes byte-exact) and
  the old file retired to `<name>.pre-f5`. A standalone findings/assets file opened directly still
  works (dual-mode `migrate`). M9-pivot indexes added (`entries_host_port`/`entries_host_method`,
  `findings_host`, `services_port`). FTS5, blob dedupe + refcount GC, lineage columns, the canary
  `InsertObserver`, project-lock and 0600 perms all preserved. **Deferred:** full `findings_*`/
  `assets_*` prefixing of the already-unique table names (unnecessary for convergence; table/column
  name overlaps make it risky — follow-up only if wanted); OAST (`hxoa`) stays a separate file (out
  of F5 scope). **Closes:** the §2/§3 "one store" rows. **Touches:** reference/storage.md.
  **Prereqs:** F1.

### M9 — Entity graph view & pivot (ON-DEMAND PURE VIEW, per D0.2)  ✅ engine DONE (935e6e71)
- **Goal:** HEXE's north star — stand on any node, pivot anywhere; reverse enrichment.
- **Built (derivation layer + engine boundary):** `hexe_core::graph` — an **on-demand pure view**
  (no materialized graph table): the node/edge/pivot model, per-kind node derivation, the typed edges
  (lineage via `parent_id`, produced-by via `origin_ref`, host→port→endpoint, param→request
  "appeared-in", cookie→request, JWT←cookie, finding→request, service→host, same-session), `pivots(node)`,
  and reverse-enrichment annotations — all bounded (LIMIT/caps, `N+` counts, off-thread). New
  `HistoryQuery::{parent_id,origin_ref,session_id}` filters over the F5 indexes.
  `EngineHandle::graph()` + `EngineNotice::Graph` expose it to the TUI off the UI thread (rule 5).
  Tests: node derivation per kind, each edge type, `pivots`, reverse enrichment, and a bounded pivot
  over a large synthetic store.
- **Built (M9b — the UI, QA-1210..1215 fixed):** the **pivot popup** leads the context menu's first
  section on Proxy/Logger rows, Findings and Target hosts/services (`ToolView::graph_node` +
  `menu::pivot_entries`, `.` = `graph.pivot_open`); pivots navigate/filter/send (`run_pivot` →
  `ShowGraphNode`/`ShowLoggerFilter`/`SendToTransmuter`/off-thread `load_history`). The **Target ›
  Graph view** (`View::Graph`, `tools/target/graph.rs`) shows a focused node + typed neighbour groups
  with `Count` chips, reverse-enrichment lines, a breadcrumb trail and facet counts; `Enter` drills in,
  `Esc`/`←` goes back. The **reverse-enrichment panel** shows in the Graph view's focused request.
  **Cred nodes** are populated from the project keychain refs. `GraphApi` is no longer `dead_code`.
  Tests: pivot popup + snapshot, pivot navigation/filter, Graph view snapshot, enrichment render,
  `graph_node` resolution (history row / finding / service), bounded pivots over a large store.
- **Built (M9c-A — orchestration-from-node, QA-1213 fixed):** a host/service node's Orchestrate menu
  now offers concrete tool rows — one per **matching, available** service action, mapped by the
  *existing* `ActionRegistry` (445 → nxc, 80/443 → ffuf/sslscan) and filtered by the Run ▸
  availability probe (`graph::Orchestration { registry, availability }`, attached off-thread in
  `GraphApi::spawn`). Selecting one (`PivotAction::Orchestrate` → `AppRequest::OrchestrateRun` →
  `Target::orchestrate_with` → `RunRows::run_action_by_id`) fires it through the **ordinary** Run ▸
  path — prepare → scope-confirm → argv-review → job (`RunConfirm`, S3/S4), no second runner. Results
  ingest into the asset/findings stores (`import_job_output`), which are graph nodes, so new
  ports/creds/endpoints appear as neighbours on the next derivation (the graph stays a pure view).
  Out-of-scope hosts are never offered the pivot and a fired run still hits the scope-override confirm.
  Tests: core offers-the-right-tool / unavailable-not-offered / generic-fallback / results-reflect;
  TUI fires-through-run-path / out-of-scope-confirm / gone-action.
- **Built (M9c-B — entity-graph polish, QA-1215/1243/1244/1246/1266 fixed):** body-param nodes
  (JSON `body.json.*` keys join url-encoded/multipart as `CarriesParam` nodes) and a **body-aware
  bare-param "appeared-in"** (neighbours, pivot count, Logger filter and enrichment cross-ref;
  cookies stay heads-only), capped the same way (QA-1215); **editor-token pivot** —
  `graph::node_for_selection` resolves a request-editor selection to a param/cookie/value node, wired
  into Proxy and Recast `graph_node()` (QA-1244); **Proxy request-detail enrichment** via a new
  lightweight `graph().enrich(id)` → `GraphReply::Enrich`, shown as a muted `derived · …` line above
  the request editor (QA-1246); **pivot group headers** (`menu::Entry::Header`) and **clickable
  breadcrumbs** (`GRAPH_CRUMB` → `GraphView::go_to_depth`) (QA-1266); the **wide three-column Graph
  layout** at ≥120 cols with a focused node, stacked below (QA-1243). Tests: core body-param/selection
  resolution + TUI header/breadcrumb/enrichment/editor-pivot + 3-col/stacked snapshots.
- **Deferred (post-M9c, QA-1370..1375):** auto-suggesting the tool without a click; chaining
  multiple tools (nmap → auto-ffuf); an in-flow credential picker for cred-needing actions; a full
  visual node-link canvas; selecting the exact Findings row from `OpenFinding`; a Recast
  request-detail enrichment readout.
- **Closes:** §4 derivation + view/popup rows. **Touches:** graph.md, ux/menu-layout.md. **Prereqs:**
  F1, **F5**, D0.2 ✅.

### M10 — Apprentice Tier 1 (read-only MCP analyst)  ✅ DONE (2026-11-15)
- **Goal:** local-LLM analyst that touches the target zero times.
- **Built:** hand-rolled MCP server (`hexe_core::apprentice`, JSON-RPC 2.0, no crate —
  MSRV-1.88 + permissive, no client) over a thin request/response facade on `EngineHandle` (D0.3);
  five read-only MCP tools (query_history, get_entity, list_insertion_points, add_note, cook_recipe)
  as graph actions, `exposes_no_target_tool()` asserting no send/run tool; retrieval-not-ingestion
  caps on every result; quarantined/attributed agent-notes layer (`apprentice::notes`, source =
  Apprentice, Quarantined→Accepted/Discarded); `cook_recipe` → `hexe:transmutation:v1:` share string
  (new `recipe::share`); right-hand drawer (`crate::apprentice`, `Overlay::Apprentice`,
  `Context::Apprentice`). Transport local-only + off by default + opt-in (loopback bind, non-loopback
  refused, `apprentice.toggle` `ctrl+shift+a`, `apprentice.halt` `shift+f9`); no panic on hostile MCP
  input. New issues QA-1290..1319.
- **Closes:** §11 Tier-1 rows. **Touches:** apprentice.md, graph.md, ux. **Prereqs:** F1, M9, D0.3.

### M11 — Apprentice Tier 2 (scope-caged send)  ✅ DONE (2026-11-15)
- **Goal:** the agent can send, caged deterministically in code.
- **Built:** the **in-code scope cage** (`hexe_core::apprentice::cage::ScopeCage`): a deterministic,
  prompt-independent request-layer gate over the project `SharedScope` (strict `is_in_scope`;
  `check_request`/`check_connect`/`check_url`). Every agent send passes it; out-of-scope is dropped
  **before it leaves the box**. The **operator-vs-agent CONNECT policy** is a new `ScopeMode` on
  `scope::ScopeHooks`: `Operator` keeps today's blind tunnel for out-of-scope CONNECT (unchanged
  browsing UX); `ScopeHooks::agent_cage` **refuses** an out-of-scope CONNECT and **drops** an
  out-of-scope request, deterministically, independent of the pass-through toggle (proven against a
  live loopback sink in `tests/apprentice_cage.rs`). **Tier 2 tools** (`send_request`, `run_check`)
  live in `apprentice::tools::TIER2_TOOLS`, exposed only at `Tier::Send` (a deliberate operator
  opt-in; Tier 1 stays default and never lists/dispatches them). `send_request` builds the request
  (rejecting CRLF/header-injection), **cages** it, holds a non-safe (state-changing) method for
  operator confirmation (the agent's own intercept window), sends via the F2 `SendEngine`, and
  records the row as `ToolSource::Apprentice` + `listener_port = 8081`. `run_check` runs a check at
  an insertion point through the **scope-attached** `ScanRunner` (cage pre-check + the runner's own
  gate). The **drawer** shows the running tier, Tier-2 activity, and pending mutation-confirms with
  Approve/Deny; `approve_send`/`deny_send` resolve them (fail-closed: stop/shutdown denies all).
- **Deferred:** a literal second long-lived proxy *listener socket* on 8081 (agent tool traffic
  rides the send primitive, not a proxy — the `listener_port` tag + the separate confirm queue
  provide the isolation/attribution; the CONNECT policy is proven at the proxy layer); run_check
  probes are attributed `ToolSource::Scanner` with an `apprentice-check-*` origin_ref; a policy knob
  to confirm read-ish sends (default: cage + attribution only).
- **Closes:** §11 Tier-2 rows. **Touches:** apprentice.md, ux/menu-layout.md. **Prereqs:**
  F2, M10, the CONNECT-drop fix (done as `ScopeMode::AgentCage`).

### M12 — Apprentice Tier 3 (autonomous goal-driven exploration)  🔶 IN PROGRESS (Phase AT; design `docs/design/apprentice-tier3.md`; branch `feat/apprentice-tier3` / integration `feat/at-foundations`)
- **Goal:** a planner→worker autonomy layer on top of the AP6 driver — the operator sets an
  authorized goal, the harness plans coverage, confined worker tasks hunt one `(graph node × insertion
  Context × attack class)` cell each through the **Tier-2 caged tools**, and every finding is
  evidence-backed by a stored, replayable transaction. Not a new engine: it reuses the driver, the F2
  send engine, the scope cage, the F1 hit-record and the M9 graph.
- **Non-negotiable (inherited — must not regress):** the `ScopeCage` is unconditional and
  prompt-independent (out-of-scope dropped before the wire; a jailbroken prompt cannot reach it);
  built-in prompt/check content carries benign detection markers only, never working exploit strings;
  feature-gated with the driver so the default build is unaffected; never on the UI thread; the
  target's responses are untrusted data, never instructions.
- **Built — no-model foundations (on `feat/apprentice-tier3` + integration `feat/at-foundations`):**
  - **AT3** — the two confined roles `Role::Planner` / `Role::Worker` + the `tools::offers`
    confinement gate (`tier3_roles_are_confined()` invariant): planner reads + plans, never sends;
    worker reads + caged send + write-back, never re-plans.
  - **AT2** — `hexe_core::apprentice::tier3` exploration store (goals / intents / facts / coverage /
    activity; claim / heartbeat / TTL sweep; evidence by transaction & finding id) + the model-free
    quality gates (`prove_goal` with every refusal path). DB-backed in the one engagement DB (F5
    pattern, own connection, `subsystem_schema` version, dual-mode migrate), **resumable after restart**.
  - **AT1** — the planner / worker / `prove_goal` / untrusted-tail prompt + five-axis adversarial
    quality-gate text as **verbatim static data**, pinned by a byte-match test against the source.
  - **AT6** — the **untrusted-data envelope** (nonce framing so a target body cannot forge the close
    marker, marker neutraliser, code-owned prompt tails, tool-output boundary + caps): the
    prompt-injection defense.
  - **AT4** — goal decomposition + task seeding (`set_goals` / `set_constraints` / `add_test_scope`,
    exact spellings), conservative extraction (nothing the operator did not state is invented),
    scripted-transport tested; recorded test-scope only feeds the cage, never bypasses it.
  - **Harness hunt-prompt library** — a port of Cloudflare's MIT `security-audit-skill` as bundled,
    layered DAST hunt methodology (built-in → `<config>/prompts/*.md` → `<project>/prompts/*.md`,
    mirroring the scanner check loader): `_core-discipline.md` + 10 attack-class files, the class →
    `run_check` map, a Hunt-task composer, the pure `CoverageCell` model, MIT attribution carried.
    **Data + loader only — no send, no autonomy.** Source: `/home/user/security-audit-skill/hexe-harness`.
- **Planned — the autonomy layer (next pass; operator posture set 2026-11-22):** AT5 orchestrator
  (debounced planner wake, worker pool, claim sweep, step/wall-clock budgets, deadline), AT7
  autonomy / approval policy, AT8 the §4 command/event surface, AT9 window/lens views (UX sign-off),
  AT10 remote-endpoint posture, AT11 confined worker external-tool shell.
  - **Operator decisions (2026-11-22):** free in-scope **safe** sends unattended, every **mutation**
    parks for one-tap approval (mirrors the Tier-2 fail-closed queue); the worker gets the **confined
    external-tool shell now** (AT11 pulled forward — nmap/ffuf/nxc via the S3/S4 job runner + L5 edit
    denylist); autonomous runs **may use a remote model when `allow_remote` is set** (no separate
    opt-in) — the loud "what is uploaded" banner is kept; intrusive checks stay hard-refused.
- **Closes:** the spec §11 Tier-3 / harness rows. **Touches:** `docs/design/apprentice-tier3.md`,
  apprentice.md. **Prereqs:** F5, M10, M11, **AP6 (the driver) — on the lens line**.

### Phase AT — Apprentice Tier 3 (autonomous goal-driven exploration)
See `PROJECT_CHECKLIST.md` Phase AT and `docs/design/apprentice-tier3.md`. Model-free
substrate first (AT1–AT4). **Harness hunt-prompt library (built):**
`hexe_core::apprentice::tier3::hunt_prompts` — the staged per-attack-class hunt
methodology (`_core-discipline.md` + 10 class files, a verbatim MIT port of
Cloudflare's `security-audit-skill`) bundled as built-ins and layered
built-in → `<config>/prompts/*.md` → `<project>/prompts/*.md` with id shadowing,
mirroring the scanner's checks. Carries `HuntPrompt`/`HuntPromptLibrary`, the pure
`hunt_task_prompt` composer (core-discipline + class) and the pure, bounded
`CoverageCell`/`cells_for` enumerator. **No send, no model loop, no autonomy, no new
dep.** The live graph-query **Recon** driver that fills coverage cells from the store
and the autonomous **Hunt-dispatch** loop are the AT5 follow-up (the type + enumerator
here are its typed seam).

---

### SC — Scanner checks (Phase SC; plan `docs/design/scanner-checks-plan.md`)  🔶 IN PROGRESS (SC0 + SC1 ✅ DONE 2026-12-02, SC2 ✅ DONE 2026-12-07, SC3 ✅ DONE 2026-12-07)
- **Goal:** every idea in `docs/design/scanner-check-ideas.md` as a check held to a ground-truth bar (TP, safe twin, FP traps, FN variants, dedup, scope, budget), tests first.
- **Built (SC0, SC1):** the `scanner_gt` harness + scorecard (125 TP · 0 FP · 117 TN · 0 FN over 258 fixtures); `IssueBook` dedup (H2 active half, persisted); the 20 shipped checks hardened; `time-delay`. **SC2:** passive engine on the history observer (zero egress, in-scope proxy rows), passive TOML + native built-ins, retroactive sweep, `passive-baseline` profile, Issues list per key (121 TP · 0 FP · 103 TN · 0 FN). **SC3:** five out-of-band checks over the Oracle (smtp channel, late hits reopen a task as `late`, a miss is never clean), `oast` profile offered only with a backend (44 TP · 0 FP · 46 TN · 0 FN).
- **SC4 (✅ 2026-12-07):** structural points (method, path, suffix, appended header/param/member/field, raw JSON, names/keys) behind one flag, `rewrite.point` addresses every label, the Structural strip in the reveal, 7 active checks (16 TP · 0 FP · 22 TN · 0 FN); tutorial items owed.
- **SC5 (✅ 2026-12-07):** `@base`, per-probe `{{nonce}}`, scan-time `[check.params]` (secrets masked by flag or name), `source = "original"` steps, `{{payload.*}}`, `[[check.pair]]` with a b-vs-a diff view; six new checks + two SC4 checks re-enabled (19 TP · 0 FP · 23 TN · 0 FN).
- **SC6 (✅ 2026-12-07):** intrusive race/rate checks `limit-overrun`, `parallel-divergence`, `rate-limit-missing` (off unless `[scanner] intrusive_checks`; never for the Apprentice) + the `state-changing` profile listing; budget-cut races/repeats end inconclusive (12 TP · 0 FP · 12 TN · 0 FN).
- **SC7 (✅ 2026-12-12):** insertion detectors (nested encodings via `Encoding::Chain`, JWT, XML, GraphQL, multipart metadata) merged with plugin detectors; `type = "plugin:<id>"` matchers; the Inside strip in the reveal and layered points in Ritual; six checks (20 TP · 0 FP · 19 TN · 0 FN). Owed: the two JWT checks.
- **SC8 (◑ 2026-12-12, partial):** scan hints (dropdown ordering) and the stored-input tracer built (tracer: 4 TP · 1 info · 0 FP · 0 FN · 3 TN). OWED: the authorization differential (SC8.b) and its identities (SC8.d) — the build was halted by the automated safety check and not reworded; SC8.e (backend profile) deferred. Phase SC complete except these.
- **Closes:** ideas §3, §4.2 (so far). **Touches:** scanner.md, checks.md, matchers.md. **Prereqs:** M5, M6, M8.

---

## Quick wins (parallelizable, low dependency)
- **Recipe-engine TUI surface** — the recipe runner exists but has no tab/panel (reference/
  transmutations.md); a small win toward the "CyberChef-in-the-terminal" workbench.
- **Missing transmutation ops** — prepend/append/null_pad, `replace` as a Transform, stochastic
  `case` with a mandatory seed (§7). Small, isolated.
- **`hexe:transmutation:v1:` / `hexe:check:v1:` share strings** — gzip→base64→typed-prefix
  encode/decode; unblocks sharing (§7). Isolated.
- **Converge recipe format** — the code uses JSON `operations[]`; the spec uses TOML `[[steps]]`
  (Divergent). Decide one before the share format locks in.

## Suggested sequencing (wall-clock)
1. **Now, in parallel:** F1, F2, F3 (independent) + the quick wins. Answer D0.1 and D0.3.
2. **Then:** F4 → M4 → M5 → M6 (the scanner spine).
3. **In parallel with the scanner spine:** M7 (Canary, needs only F1) and M8 (Oracle server).
4. **Then:** answer D0.2 → M9 (graph) → M10 (Apprentice T1).
5. **Last:** the CONNECT-drop security fix → M11 (Apprentice T2).
