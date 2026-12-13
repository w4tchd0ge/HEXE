# HEXE — Design Spec

*As of 2026-11-13*

A terminal-native, keyboard-first web security testing tool. This spec captures the architecture and feature decisions made so far — the data model, the scanner, and the local-LLM agent — so they survive between sessions.

> Status legend: **[locked]** decided · **[open]** needs a decision · **[v2]** deliberately deferred

---

## 1. Vision & Positioning

HEXE is a terminal-native web pentesting tool: keyboard-first (but pleasant for mouse users), free, no account required. It exists because other proxy software is powerful but user-hostile and slow to add features, or nicer but doesn't go far enough. The goal is to become *the* web pentesting tool — not by cloning other proxy software with fewer bugs, but by doing the things a GUI-first, stateful-blob app structurally **cannot**.

The explicit non-goal is feature-parity-as-identity. Where HEXE matches other proxy software (e.g. a scanner), it does so on a different axis, not by reimplementing its internals.

**Three core bets:**
1. **The entity graph** — one place where an entire engagement lives, and any finding/host/param/request pivots to any other. This is HEXE's identity.
2. **A scanner that surpasses those in other proxy software** — via *insertion mode* and a plug-and-play check/matcher/transmutation framework, not a from-scratch detection engine.
3. **Apprentice** — a local-LLM agent driving HEXE over MCP, caged by the proxy.

Supporting differentiators that fall out of the architecture: self-hosted OAST (**Oracle**), cross-surface **Canary** tracking, and a plaintext/git-friendly engagement format.

---

## 2. Architectural Foundations

Almost everything in this spec is a consequence of **two decisions**. Protect them.

### Decision 1 — One canonical transaction store
Every HTTP request/response pair anywhere in HEXE — proxy, Recast, scanner, Apprentice — is a row in **one** store. Proxy history, Recast, and the scanner are not separate logs; they are *producers into* and *views over* the same table.

This is the structural win over other proxy software, which silos proxy history, request re-sending and fuzzing into logs you cannot query together. HEXE has one log, so cross-surface search (and Canary) is free.

### Decision 2 — One shared step/send primitive
There is a single notion of "a step" and "a send plan." The scanner's sequence checks and Recast's bound-tab sends are the *same* machinery with different trim. Binding, connection strategy, and sync are implemented once.

### The entity graph is a view, not a system
The graph (§4) is **not** a second datastore to build and keep in sync. Hosts, params, cookies, JWTs, findings, and insertion points are **derived nodes** over the transaction store; `parent_id` and `origin_ref` columns are its edges. Build the store well and the graph is a query layer.

---

## 3. Storage Model

Split by nature of the data:

- **Config → plaintext, git-friendly.** Checks, recipes/transmutations, scope, notes. Small, diffable, PR-able, shareable. Lives in the engagement repo.
- **Traffic → per-engagement SQLite (+ FTS5).** The request/response firehose. One file per engagement, no daemon, embeddable, fast full-text search, scales to hundreds of thousands of transactions. Not line-diffable — and traffic doesn't need to be.

> The earlier "engagement = git repo" principle applies to **config**, not traffic. 100k requests as 100k text files in git is the wrong design.

### Transaction row **[locked]**
```
id            monotonic + uuid
source        proxy | recast | scanner | apprentice
port          8080 (operator) | 8081 (apprentice)
ts, duration_ms
request_blob  response_blob      # content-addressed by hash
host method path status length mime
session_id                       # cookie-jar / flow grouping
origin_ref                       # scan+check+step, or Recast tab, that produced it
parent_id                        # resend/mutation lineage
tags, note
```

- **Content-addressed blobs**: store each unique request/response body once, reference by hash. Scanner/Recast resend near-identical requests constantly; dedupe keeps the store small and makes "mutation of X" a cheap pointer.
- **Store scope [locked]: per-engagement.** Matches scope-isolation thinking; "archive/share this engagement" becomes a single-file operation.

What this one decision unlocks: Canary (§10) becomes a token table + insert-time matcher; the graph (§4) is a view over these rows; Apprentice (§11) retrieves over the DB instead of eating raw history; `source`/`port` keep operator vs agent traffic auditable.

---

## 4. Entity Graph & Pivot — the north star

Everything ingested or captured is a **node**: an nmap host, an open port, an ffuf/discovered endpoint, a query/body param (name and value distinct), a cookie, a decoded JWT, a cred from nxc, a finding, an insertion point. Edges are typed; **finding → request is just one edge type**.

- **Pivot anywhere → anywhere.** Stand on any node, one keypress shows every sensible next action. (Kills the "copy ffuf output to hand-build a request" pain as a *special case* of a general capability.)
- **Reverse enrichment.** When you capture a request in the proxy, HEXE auto-annotates it from everything else it knows: "this host also has 445 open; this param appeared in your ffuf hits; this cookie decodes as a JWT with `alg=none`." Other proxy software makes *you* be the correlation engine.
- **Orchestration from a node.** Select a node → HEXE suggests/fires the right next tool (445 → nxc, login form → ffuf/hydra) and pipes results **back into the graph**. The proxy becomes one lens on an engagement, not the whole app.

---

## 5. The Scanner — Insertion Mode, Checks & Matchers

**Design principle: payloads stay dumb; detection stays separate.** Payloads are just strings, recipes transform them, matchers decide if they worked. Three orthogonal pieces, so a contributor can drop in a wordlist without writing code.

### Insertion mode
Hover a request, press **Ctrl** → HEXE highlights context-aware insertion points (param names/values, custom headers for 403 bypass, Host header, JSON body nodes for NoSQL / prototype pollution, path segments, cookies…). Click a point → a dropdown offers "quick scan for → path traversal" etc., optionally combined with a transmutation recipe.

- **Insertion-point detectors are pluggable**, using the same interface as checks: a detector parses a request and emits points tagged with a context label. Keeps the highlighter from becoming a 4000-line hardcoded blob, and lets the community add GraphQL fields, JWT claims, protobuf fields later.
- **The dropdown is a join**: `checks whose contexts ∩ the hovered point's context`. That's why it feels like it reads your mind — it's not magic, it's a filter.

### Context taxonomy **[locked, extensible]**
Hierarchical labels, so matching can be broad or narrow. Also reused as an **addressing scheme** for `rewrite` (§6).
```
path.segment            path.full
param.name              param.value
body.form.name          body.form.value
body.json.key           body.json.value   (+ json-path)
body.xml.*              body.multipart.*
header.name             header.value      (+ :custom / :standard / header:Host)
cookie.name             cookie.value
jwt.claim   graphql.field   protobuf.field   ← later, via plugins
```
Example: a 403-bypass check is `contexts = ["header.value:custom"]` and simply won't appear when hovering a standard header. Host injection is `["header:Host"]`.

### Matchers — the detection contract
Renamed from "oracle" (that word is now the OAST server, §9). The term `oracle` in the schema is **`matcher`**. Every matcher implements `evaluate(ctx) -> Verdict`:
```
ctx = { baseline, controls[], test, payload{raw,transformed}, insertion, timing, oast[] }
Verdict = { matched: bool, confidence: 0..1, evidence: [...], matcher: id }
```

| matcher   | fires when                                   | key args |
|-----------|----------------------------------------------|----------|
| `reflect`  | payload/canary echoed in response            | `where` (body/headers), `decoded` (look for pre-encoding form) |
| `signature`| regex/string set matches                     | `patterns`, per-pattern weight |
| `diff`     | test diverges from baseline beyond control noise | `dimensions`: status, length, body-similarity |
| `time`     | test RTT exceeds baseline by the injected delay | `threshold`, `samples` |
| `callback` | out-of-band hit carries the injected token (reads **Oracle**, §9) | `channels`: dns/http |
| `anomaly`  | status/length/type outside control distribution | for broad fuzzing |

**Calibration is mandatory, not optional.** Before firing payloads, the check sends the original value plus 1–2 benign canary controls, so `diff`/`anomaly` ignore CSRF tokens, timestamps, and dynamic junk. This is the #1 reason homegrown scanners get a bad reputation; it's cheap to bake in.

**Checks reference a matcher *expression*, not one matcher** (blind SQLi = `time OR callback OR signature`):
```toml
[check.detect]
mode = "any"          # any | all
  [[check.detect.of]]
  type = "signature"
  patterns = ["SQL syntax.*MySQL", "ORA-[0-9]{5}"]
  weight = 1.0
  [[check.detect.of]]
  type = "time"
  threshold_ms = 5000
  samples = 2
  weight = 0.8
```
Combined confidence = weighted blend; `mode` decides whether one hit suffices. Weights also rank findings (a `signature` hit outranks a lone `diff`).

### OAST **[locked as reason-to-switch]**
A self-hosted interaction server (**Oracle**, §9) on the user's VPS/jump host makes blind SSRF/XXE/RCE findable for free, with no third-party to trust — a headline differentiator vs paid hosted interaction servers.

---

## 6. Checks: Single & Sequence

**`kind = "single" | "sequence"` discriminator [locked].** A `single` check is a degenerate one-step sequence; the engine always runs sequences internally, and `single` is terse sugar (payloads + detect at the root). **One execution path.**

### Example — single
```toml
[check]
id = "path-traversal-unix"
name = "Path Traversal (Unix)"
kind = "single"
severity = "high"
tags = ["traversal", "lfi"]
contexts = ["param.value", "path.segment", "header.value:custom"]
payloads = "@payloads/traversal-unix.txt"
recipe   = "double-url-upper"        # optional transmutation chain

[check.detect]
mode = "any"
  [[check.detect.of]]
  type = "signature"
  patterns = ["root:.*:0:0:", "\\[boot loader\\]"]
  weight = 1.0
  [[check.detect.of]]
  type = "diff"
  dimensions = ["length", "body_similarity"]
  weight = 0.4

[check.run]
calibrate = true
control_samples = 2
max_requests = 40
```

### Sequence model
Ordered steps; each step is `source = "insertion"` (the request under test, payload placed at the hovered point) or `source = "template"` (a request you define). **Exactly one insertion step** — that's the link to insertion mode.

- **`detect.on` names which step's response the matcher judges.** Prototype pollution poisons in step 1, surfaces in step 2 → native, not a hack.
- **Variables: `capture` → `rewrite`.** A step captures from its response (`regex`/`json`/`header`); later steps reference `{{name}}`. `rewrite.point` uses the **context taxonomy** as an addressing scheme — the same `body.form.csrf` labels that drive Sigils also patch in a captured token. One taxonomy, two jobs.
- **Shared cookie jar across steps by default** (session continuity); opt-out for isolated-session checks.
- Variable namespace: `{{target.host}}`, `{{payload.raw}}`, `{{payload.transformed}}`, `{{<capture-name>}}`.

```toml
[check]
id = "proto-pollution-server"
kind = "sequence"
contexts = ["body.json.key"]
payloads = "@payloads/proto-pollution.txt"

[[check.step]]
id = "poison"
source = "insertion"

[[check.step]]
id = "observe"
source = "template"
request = """
GET /api/config HTTP/1.1
Host: {{target.host}}
"""

[check.detect]
on = "observe"
mode = "any"
  [[check.detect.of]]
  type = "signature"
  patterns = ["\"polluted\"\\s*:\\s*true"]
  weight = 1.0
```

CSRF-refetch / second-order pattern:
```toml
[[check.step]]
id = "fetch_form"
source = "template"
request = "GET /profile/edit HTTP/1.1\nHost: {{target.host}}"
  [[check.step.capture]]
  name = "csrf"
  from = "body"
  via  = "regex"
  pattern = "name=\"csrf\" value=\"([^\"]+)\""
  required = true          # missing capture → INCONCLUSIVE, not failed

[[check.step]]
id = "submit"
source = "insertion"
  [[check.step.rewrite]]
  point = "body.form.csrf"
  value = "{{csrf}}"
```

### Canonical cases covered
- **Second-order** — store in step 1, read in step 2, `detect.on = step2`.
- **Prototype pollution** — poison + observe (above).
- **Race** — a step fired many times / simultaneously (below).

### Send plans — the shared primitive **[locked]**
Factored out so Recast (§8) and the scanner share it. Two **orthogonal** axes:

| field pair | axis | catches |
|---|---|---|
| `parallel` + `sync` | simultaneity | limit-overrun races (single-packet / last-byte) |
| `repeat` + `rate`   | volume/throughput | rate-limit probing, timing, brute-ish loops |

```toml
[[check.step]]
id = "race"
source = "insertion"
parallel = 30
sync = "single_packet"
# and/or
repeat = 100
rate = 50          # req/sec
```

**Send modes (used by both Recast and scanner steps):**
- `single` — current request only
- `sequence.shared_conn` — bound steps in order, one keep-alive connection
- `sequence.multi_conn` — bound steps in order, fresh connection each
- `parallel.single_packet` — all fired together with single-packet/last-byte sync

### Wrinkles **[partly open]**
- **Required captures → `inconclusive` verdict** (distinct from "no vuln"). **[locked]**
- **Calibration cost** in sequences is `steps × control_samples × payloads`; for sequences, calibrate only the `detect.on` step where possible, and allow `calibrate = false` when a signature makes a baseline pointless. **[locked]**
- **Parallel steps change the matcher contract**: `ctx.test` becomes `test[]` (a response-set). This ripples into the evidence format. **[open — see §12]**
- **Teardown / state cleanup** for state-mutating checks: reserve an optional `teardown` step; don't build it v1. **[v2]**

---

## 7. Transmutations & Recipes

The input-transform tab/engine. Named **Transmutations** (alchemical transformation — themed and self-explanatory).

- **A transmutation** = one pure, **deterministic** transform. Set to start: `url_encode` (mode: all | special), `html_entity`, `hex`, `unicode_escape`, `base64`, `case` (mode, seed if stochastic), `prepend`, `append`, `replace`, `null_pad`. Each is `bytes -> bytes`. Anything stochastic (random-case) **must** take a seed so a shared recipe reproduces byte-identically.
- **A recipe** = a saved ordered chain of transmutations (= the scanner's `recipe.steps`).
- **Sharing**: `gzip(toml)` → base64 → typed prefix `hexe:transmutation:v1:…`. The `v1` lets the format evolve. Same scheme works for sharing a whole check (`hexe:check:v1:…`).
- The tab doubles as a **live payload workbench** — type an input, watch it mutate down the chain, save the chain. A standalone "CyberChef-in-the-terminal" feature even outside the scanner.

```toml
# recipes/double-url-upper.toml
id = "double-url-upper"
[[steps]]
op = "url_encode"
mode = "all"
[[steps]]
op = "url_encode"
[[steps]]
op = "case"
mode = "upper"
```

**v1 scope [locked]: payload-only.** Recipes do not mutate request structure (content-type flips, body re-wrapping); that belongs to the check/insertion layer. Keeps recipes composable and safe to share blind.

---

## 8. Recast

HEXE's request re-sender (recast a spell = re-send a request). Bind multiple request tabs and send them with the four send modes from the shared send-plan primitive (§6):

- single cast (current tab only)
- sequence over a single connection
- sequence over multiple connections
- parallel single-packet (race)

**Key reuse:** a bound Recast sequence **is** the sequence-check step engine (capture/rewrite) **minus** payloads and matcher. The `{{csrf}}`-style passing between bound tabs is the exact same machinery as §6. Binding is implemented once; Recast and the scanner both consume it.

```
Recast bound group = steps + send plan            (no payloads, no detect)
Scanner sequence   = steps + send plan + payloads + detect
```

---

## 9. Oracle (OAST / self-hosted interaction server)

A self-hosted **DNS + HTTP interaction listener**, run on the user's own VPS/jump host. Free, no subscription, no "trust a vendor's server with my callback data."

- An incoming interaction's token **correlates back to the exact check + insertion point** that fired it.
- Consumed by the `callback` matcher (§5).
- Thematically apt: an oracle receives omens from beyond your line of sight — exactly what an out-of-band callback is.
- A **Canary** token (§10) can optionally double as an Oracle payload, covering in-band + out-of-band with one probe.

This is a primary reason-to-switch feature versus paid hosted interaction servers.

---

## 10. Canary

User-created short, high-entropy tokens with an eyeballable prefix (`cnry_7fQ2xZ`), named/labelled ("admin-id-probe"), pasted into requests anywhere. A separate **Canary tab** finds every request/response that carried or reflected the token **across ALL surfaces** — proxy history, Recast, scanner, Apprentice — automatically, because there is one transaction store (§2–3).

### Transmutation-aware match set **[locked]**
A canary isn't "a string to find"; it's "a string + the forms it might wear." The match set is a list of **transmutation chains** applied to the token (identity = raw).

```toml
[canary]
id    = "cnry_7fQ2xZ"
label = "admin-id-probe"
match = ["defaults", "base64 -> url_encode"]   # presets + any saved chain
active = true
```
- `defaults` preset: raw, url-encode, url-encode-all, double-url, base64, hex, html-entity, unicode-escape.
- Each hit records **which form matched** → "sent raw in the request → came back base64 in the response body." You read how input flows through the system, not just that it reflected.

### Two-tier matching **[locked]**
- **Indexed forms** (defaults + anything marked persistent): variants precomputed at creation, matched on **every** transaction insert. Compile all active canary-variants into **one Aho-Corasick automaton** → a single `O(blob length)` pass per request regardless of how many canaries/forms are active. Scales to a busy proxy.
- **Ad-hoc forms**: adding a new chain later triggers a **retroactive scan** over existing blobs (cheap — one store, one pass), then promotes the chain to indexed. This is the payoff of "modify what we're looking for": realize "try hex too" mid-engagement, add it, HEXE re-sweeps history *and* watches new traffic — no re-sending.

### UX
The Canary tab is a **live workbench**: a toggle row of forms (raw / url / base64 / hex / +custom chain) that re-filters the hit view instantly.

### Deferred / optional
- **Reverse matching [v2]**: take a suspicious response region, run decode chains, see if the canary falls out (catches unknown encodings). Ambiguous and heavier → a manual "deep scan this response" action, not insert-time.
- **Oracle cross-link**: a canary token doubling as an OAST payload (§9).

---

## 11. Apprentice (MCP + separate local LLM)

An optional AI operator. **HEXE is the MCP server; a local LLM is the client; the MCP tools ARE the graph actions.** The agent is "just another operator pressing the same keys."

MCP tools (same API the TUI uses): `query_history`, `get_entity`, `list_insertion_points`, `run_check`, `send_request`, `add_note`, `cook_recipe`.

**Non-negotiables (these are security instincts, and they're right):**
1. **Local-LLM-first.** Engagement traffic is creds/PII/client secrets under NDA. Cloud is opt-in and loud. "Your pentest data never leaves your box" is a marketing line, not just a feature.
2. **Isolation.** Separate connection, separate intercept window, separate **port 8081**. Agent notes stored as a distinct, clearly-attributed, diffable/deletable layer — never mixed with operator notes. Everything the agent emits is quarantined-until-reviewed.
3. **Scope-only mode enforced DETERMINISTICALLY at the request layer** — an allowlist of host/port/path **in code**. The agent proposes a request; HEXE drops anything out of scope *before it leaves the box*. **Never enforce scope with the prompt.** The claim to make: "the Apprentice is caged by HEXE, not by a system prompt."
4. **Retrieval, not ingestion.** Full history blows any context window; the agent queries the graph (search/summarize tools), never eats raw bytes. (Another reason the store/graph is load-bearing.)

**Trust ladder:**
- **Tier 1 — read-only analyst.** Reads history, IDs the tech stack, suggests attack vectors, writes scripts from history, cooks recipes and hands them back as base64 for *you* to import. **Touches the target zero times.** Ships first — almost all value, almost no risk, earns trust before it ever sends a packet.
- **Tier 2 — can send requests**, scope-caged, human-confirms mutations.

Name keeps the witch theme and encodes the relationship: it assists, it's supervised, it doesn't hold the wand.

---

## 12. Lexicon & Open Questions

### Lexicon
| term | meaning | themed? |
|---|---|---|
| **scanner** | the scan engine | plain (by choice) |
| **insertion mode** | Ctrl-reveal of attack points on a request | plain |
| **payload library** | shareable collection of checks/payloads | lightly |
| **Transmutations** | input-transform tab; recipes = chains of transmutations | yes |
| **Recast** | re-send requests; bound-tab sends | yes |
| **Oracle** | self-hosted OAST interaction server | yes |
| **Canary** | cross-surface token reflection tracking | yes |
| **Apprentice** | local-LLM agent over MCP | yes |
| **Coven** | collaboration feature | yes |
| **matcher** | internal detection primitive | plain (load-bearing) |
| **send plan** | shared send-strategy primitive (Recast + scanner) | plain |
| **check** | a scan unit `{context, payloads, transmutation, matcher}` | plain |

### Open questions / decisions pending
*(none blocking — D0.2 resolved below)*
- **Sequence `teardown` / state cleanup [v2]**.
- **Reverse-canary deep-scan scope [v2]**.

### Settled 2026-11-15 (D0.2 — transaction → entity-graph derivation)
- **Graph = on-demand pure view** `[locked]`: nodes/edges are derived by querying the store (over F1's indexed `parent_id`/`origin_ref`/`session_id` columns + FTS5) at view/pivot time — **no materialized graph table** to keep in sync (spec-true: "the graph is a view, not a system"). Add targeted indexes for hot pivots.
- **Single converged store first** `[locked]`: before deriving the graph, fold the findings (`hxfi`) and assets/nmap/nxc (`hxas`) DBs into the one traffic store (as tables or SQL views over it), so the graph derives from **one** DB — reverses F1's deferral of the 4-DB convergence. This becomes a prerequisite milestone (roadmap **F5**) before **M9**.

### Settled 2026-11-14 (from the audit — these resolve the gating decisions)
- **Matcher model: flat 6 matchers** `[locked]`. The detection primitive is a `matcher` (this term wins; the `docs/design/scanner.md` 3-channel `Detector` architecture and its 3-state verdict are **superseded**). Six flat matchers — `reflect`, `signature`, `diff`, `time`, `callback`, `anomaly` — each `evaluate(ctx) -> Verdict { matched: bool, confidence: 0..1, evidence, matcher }` (as §5 already describes).
- **Matcher evidence / hit-record format** `[locked]`: a unified, store-backed `HitRecord { matcher_id, confidence, txns: [transaction_id], spans: [{txn, req|resp, byte_range}], set_summary? }`. A single request/response pair is a length-1 `txns`; a parallel step's response-set is N. Evidence references the transaction store by id (no inline blob copies), mirroring `single = degenerate sequence`. Shared by findings, the Canary tab, and Apprentice.
- **Recipe file format = TOML `[[steps]]`** `[locked]` (matches checks/scope/keymap config and the `hexe:…:v1:` share string); the shipped JSON `operations[]` reader is migrated.
- **Engine/MCP surface** `[locked]`: the TUI↔engine boundary is `EngineHandle` method calls + a coalescing `EngineNotice` channel (not a `Command` mpsc enum — a doc error the audit corrected); the Apprentice MCP server binds to the same `EngineHandle` via a thin request/response facade.

### Settled earlier rounds
- `kind = single | sequence`, with single = degenerate one-step sequence.
- Per-engagement SQLite traffic store; plaintext/git config.
- `matcher` as the detection term; `Oracle` reserved for OAST.
- Send plan factored out and shared by Recast + scanner.
- Transmutation-aware Canary with two-tier (indexed + retroactive) matching.
- Mandatory calibration; payloads-dumb / detection-in-matchers.
