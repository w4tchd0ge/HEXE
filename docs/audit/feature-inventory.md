# HEXE — Feature inventory & gap analysis (Phase 1)

Audit of the **actual code** against the target-state spec `docs/hexe-spec.md` (§1–§12).
Companion to `docs/audit/repo-map.md`. Status ∈ {Implemented, Partial, Missing, Divergent}.
Every code claim is cited `path/file.rs:line`; unverifiable claims are marked **UNVERIFIED**.
Generated 2026-11-14 by parallel read-only audit; code = ground truth, spec = target.

## Executive rollup

| Spec area | § | Headline status |
|---|---|---|
| One canonical transaction store | §2/§3 | **Partial / Divergent** — traffic IS one `entries`+`messages`+FTS5 table keyed by `source` (proxy/recast/ritual), but **no** content-addressed/deduped blobs, **no** `parent_id`/`origin_ref`/`session_id`/uuid, no `apprentice` source; findings/assets/oast live in **3 more DBs** (four total vs the one-store ideal) |
| Shared step/send primitive | §2/§6 | **Missing** — Recast & Ritual are separate engines sharing only `net::Client::send` (single request); no send-plan, no send modes, no bound sequence, no race/single-packet |
| Entity graph & pivot | §4 | **Missing** — only Sitemap is a real derived view; findings→request is loose text provenance in a separate DB; no node/edge types, no pivot, no reverse-enrichment, no orchestration-from-node |
| Scanner: insertion mode | §5 | **Partial** — insertion-point *model* is real & tested (serves Ritual) but a **flat 8-variant enum**, not the hierarchical taxonomy; no hover+Ctrl reveal UI, no checks∩context dropdown, no pluggable detectors |
| Scanner: matchers / engine | §5 | **Missing** — no `evaluate(ctx)->Verdict`, no calibration, no matcher expression, no scanner engine; only reserved plugin metadata; `docs/design/scanner.md`'s 3-channel Detector **diverges** from spec's 6 matchers |
| Checks (single/sequence) | §6 | **Missing** — no check model/loader/engine; only `CheckMeta` reserved metadata |
| Transmutations & recipes | §7 | **Partial** — 5 of ~10 ops + live workbench; missing prepend/append/null_pad/replace-as-transform/stochastic-case; recipes exist but **divergent** JSON/Cauldron format (not spec TOML); no `hexe:transmutation:v1:` share string |
| Recast | §8 | **Partial** — single-cast Repeater only; no tab binding, no four send modes, no capture/rewrite |
| Oracle / OAST | §9 | **Partial** — interactsh client + correlation + poll/store + UI; self-hosted `hexe-oracle` server **unbuilt**; `callback` matcher missing (no scanner engine) |
| Canary | §10 | **Missing** — no canary module, no `cnry_` token, no aho-corasick dep |
| Apprentice (MCP + LLM) | §11 | **Missing** — zero MCP/LLM/agent code, single proxy listener (no port 8081); but deterministic request-layer scope enforcement **does** exist in code (operator-scoped) |
| Lexicon | §12 | names present: scanner, insertion mode, transmuter, recast, oracle/oast, check; **`matcher` divergent** (intercept/scope matching, not scanner detection); Canary/send-plan/apprentice absent |

**One-line verdict:** the *foundations the spec leans on* — a lineage-bearing single transaction store, a shared send-plan primitive, and the entity-graph view — are the weakest spots, and every headline feature (scanner, Canary, Apprentice) depends on them. Full per-feature tables with citations follow.

---

## §2–§4 — Storage, transaction store & entity graph

# Audit — Slice A: Storage Model & Entity Graph (§2, §3, §4)

*Code audited against `docs/hexe-spec.md` (as of 2026-11-13). Read-only pass, branch `main`. Line numbers are at time of audit.*

Status ∈ {Implemented, Partial, Missing, Divergent}. Code claims cite `path:line` or a fully-qualified symbol; **UNVERIFIED** where not checked; **DIVERGENT** where code and spec disagree.

---

## §2 — Architectural Foundations

| Feature | Spec § | Status | Code references | Notes/divergences |
|---|---|---|---|---|
| **Decision 1 — ONE canonical transaction store** (proxy/Recast/scanner/Apprentice are producers into & views over one table) | §2 | **Implemented** (for the surfaces that exist) | `crates/hexe-core/src/history/schema.rs:26-69` (single `entries` + `messages` + `entries_fts`); `history/mod.rs:4-6` (module doc: "One store, many views (G3)") | Genuinely one table, not per-tool logs. Every row carries a `source` tag (see below). Proxy/Recast/Ritual all write here. Only partial because two of the four named producers do not exist yet: **Scanner** is reserved (no engine, see §5 note) and **Apprentice** is entirely absent, so "one store shared by all four" is true by construction but untested against scanner/apprentice load. |
| `source` column discriminates producers (`proxy\|recast\|scanner\|apprentice`) | §2/§3 | **Divergent** | `history/schema.rs:28` (`source TEXT NOT NULL`, `entries_source` index :62); enum `history/mod.rs:85-98` `ToolSource {Proxy, Recast, Ritual, Scanner, Extension, Tool(String)}`; `as_db`/`from_db` :102-127 | Spec's four values are `proxy\|recast\|scanner\|apprentice`. Code has `proxy`, `recast`, `scanner` but **no `apprentice`**; adds `ritual`, `extension`, `tool:<name>` not in the spec enum. `scanner` tag is defined but never written (no scanner engine). Pre-rename tags `repeater`→`recast` (schema v3, :104) and `intruder`→`ritual` (v4, :107) rewritten in-place. |
| Cross-surface search is "free" (one log → one query) over all producers | §2 | **Partial** | FTS5 `entries_fts` virtual table `history/schema.rs:69` (`trigram` tokenizer over url/host/heads); `history/query.rs` | The query/FTS layer exists and spans every row regardless of `source`, so cross-surface search works for the producers that write rows. Not full because the Canary insert-time matcher (§10, the headline beneficiary) and scanner/apprentice producers are absent. |
| **Decision 2 — ONE shared step/send primitive** (scanner sequence == Recast bound sends; binding/connection-strategy/sync built once) | §2/§6/§8 | **Divergent / Missing** | Recast engine: `recast/engine.rs:254` `RecastEngine`, `:302 send(set, tab)`, `recast/tab.rs:276` `SendSpec`. Ritual engine: `ritual/runner.rs` `Attack`/`AttackConfig`/`AttackHandle` (:171,:378,:642). Shared low-level client only: `net/mod.rs:24` `Client, Connection, Exchange, SendOptions` | No unified "step" / "send plan" type exists. Recast and Ritual are **separate engines** that share only `net::Client`, not a factored send-plan primitive. No `SendPlan`/`SendMode`/send-mode enum anywhere (`single \| sequence.shared_conn \| sequence.multi_conn \| parallel.single_packet` are unimplemented). Recast has **no bound multi-tab group send** — only per-tab single send (`send(set, tab)`); `parallel`/`sync`/`repeat`/`rate` send-plan axes absent. The `Step` type in `recipe/run.rs:19` is a Transmuter recipe transform step, unrelated to send plans. |
| **Entity graph is a VIEW, not a second store** (derived nodes over the store; `parent_id`/`origin_ref` as edges) | §2 | **Divergent** | Schema `history/schema.rs:26-58` has **no `parent_id`, no `origin_ref`, no `session_id`** columns. Nearest derived view: `sitemap/mod.rs` (path/host/param tree over `entries`) | The two columns the spec names as "the graph's edges" do not exist in the transaction store, so the graph-as-query-layer substrate is not in place. A *partial* derived view exists (Sitemap, see §4). Findings carry a loose text provenance pointer (`Origin.reference`, `findings/model.rs:228-235`) rather than a store-level edge. |

---

## §3 — Storage Model

### Split by nature of data

| Feature | Spec § | Status | Code references | Notes/divergences |
|---|---|---|---|---|
| Config → plaintext, git-friendly (scope, notes, checks, recipes in the engagement repo) | §3 | **Partial** | Scope: `scope/mod.rs:529 to_toml` / `:536 from_toml` (serde+TOML). Recipes: `recipe/mod.rs:29` `export/import/load/save/scan`. Project manifest: `project/manifest.rs` (`project.toml`). Findings as Markdown stash: `findings/` (see note). | Scope and recipes are plaintext/TOML/file-based as specified. **Checks** (scanner TOML `[check]`) do not exist — no scanner (see §5 reserved). "Notes": free `tags`/note config not modelled as a git file; per-row notes live in the SQLite `comment` column (`history/store.rs:315 set_comment`), i.e. in traffic DB, not plaintext config — partial divergence from "notes → plaintext". |
| Traffic → per-engagement SQLite (+FTS5), one file, no daemon | §3 | **Implemented** | `history/schema.rs:26-69`; WAL `schema.rs:191 enable_wal`; FTS5 `:69`; per-engagement file opened by path `history/store.rs` (`HistoryStore::open`) | Embeddable rusqlite, FTS5 trigram, WAL. One file per engagement, path-opened. Matches spec. |
| Store scope: **per-engagement** | §3 | **Implemented** | `history/store.rs` `HistoryStore::open(path, …)`; project opens its own DB (`project/manifest.rs`) | One DB file per project/engagement; "archive/share" is a single-file op as the spec intends. |

### Transaction row fields **[locked]** (spec §3) → actual `entries`/`messages` columns

| Spec field | Spec § | Status | Code references | Notes/divergences |
|---|---|---|---|---|
| `id` — **monotonic + uuid** | §3 | **Divergent** | `history/schema.rs:27` `id INTEGER PRIMARY KEY AUTOINCREMENT` | Monotonic rowid present; **no uuid component** anywhere (`grep uuid` in `history/` = none). Spec's dual monotonic+uuid id is not implemented. |
| `source` — proxy\|recast\|scanner\|apprentice | §3 | **Divergent** | `schema.rs:28`; `ToolSource` `mod.rs:85-98` | Column present; value set differs (no `apprentice`; adds `ritual`/`extension`/`tool:*`). See §2 row above. |
| `port` — 8080 (operator) \| 8081 (apprentice) | §3 | **Divergent** | `schema.rs:39` `port INTEGER NOT NULL` | The column stores the **target/destination port** (with `scheme`/`host`, used by `hexe_in_scope` `schema.rs:135-165`), **not** the operator-vs-apprentice listener port (8080/8081) the spec defines. The spec's audit axis (operator vs agent traffic) is not captured by any column. |
| `ts`, `duration_ms` | §3 | **Partial / Divergent (finer)** | `schema.rs:30 started_us`, `:31 completed_us`, `:32 connect_us`, `:33 tls_us`, `:34 ttfb_us`, `:35 total_us` | Timestamps present but in **microseconds** and split into a richer timing set (connect/tls/ttfb/total) rather than a single `duration_ms`. More detail than spec, so not a gap; naming diverges. |
| `request_blob`/`response_blob` — **content-addressed by hash** | §3 | **Divergent** | `messages` table `schema.rs:64-68` (`request BLOB NOT NULL, response BLOB`, PK = entry `id`); insert `history/store.rs:383` `INSERT INTO messages (id, request, response)` | Blobs are stored **inline, one copy per entry id** — **no hashing, no content-addressing, no dedupe table**. Directly contradicts the spec's "store each unique body once, reference by hash" and its "mutation of X is a cheap pointer" payoff. |
| `host method path status length mime` | §3 | **Partial** | `schema.rs:38 host`, `:42 method`, `:40 url`, `:41 status`, `:44 req_len`/`:45 resp_len`, `:46 mime` (+`:47 media_type`) | host/method/status/mime present; `length` split into `req_len`+`resp_len` (richer). **`path` stored as full `url`** (`:40`), not a separate path column (R6 added `entries_url` index `:115`). Plus many extra columns (`scheme`, `http_version`, `title`, `has_params`, `tls`, `outcome`, `error`, truncation flags, `oversize`). |
| `session_id` — cookie-jar / flow grouping | §3 | **Missing** | not in `schema.rs:26-58` (nearest: `exchange_id INTEGER` :29, links the HTTP exchange, not a session) | No `session_id` column. `exchange_id` groups a request/response exchange (and WS upgrade), not a cookie-jar/flow session. |
| `origin_ref` — scan+check+step or Recast tab that produced it | §3 | **Missing (in store); Partial elsewhere** | absent from `entries`. Analogue only on findings: `findings/model.rs:228-235` `Origin{kind, reference}` | No `origin_ref` column on transactions. Findings carry a loose provenance string (`"#42"`, a tab name) but that is finding→source, not a transaction-row origin. |
| `parent_id` — resend/mutation lineage | §3 | **Missing** | absent from `schema.rs:26-58` | No lineage column; "mutation of X" lineage not recorded. Combined with the lack of content-addressing, the spec's cheap-pointer resend model is wholly absent. |
| `tags` | §3 | **Missing/Divergent** | no `tags` column; nearest `comment TEXT :56`, `highlight TEXT :57` | No multi-tag column on transactions. A single free-text `comment` (`store.rs:315`) and a `highlight` colour (`store.rs:330`) stand in; not the spec's `tags`. |
| `note` | §3 | **Implemented (renamed)** | `schema.rs:56 comment`; `history/store.rs:315 set_comment` | The spec's `note` is the `comment` column. Functional match, name diverges. |

### Other §3 claims

| Feature | Spec § | Status | Code references | Notes/divergences |
|---|---|---|---|---|
| Content-addressed blob dedupe (unique body stored once) | §3 | **Missing** | `messages` `schema.rs:64-68`; insert `store.rs:383` | See request/response row above — no hash/dedupe at all. |
| Separate stores for non-traffic data (findings, jobs/assets, OAST) | §3 (by implication) | **Implemented** | Findings DB `findings/store.rs:71` app_id `hxfi` (`0x68786669`); Assets/jobs DB `assets/store.rs:121` `hxas` (`0x68786173`), jobs table in `assets/`; OAST DB `oast/store.rs:78` `hxoa`; history `schema.rs:21` `hxhi` | **Four separate SQLite files** (hxhi/hxfi/hxas/hxoa), each with its own `application_id` and migrations. Consistent with §3's "split by nature of data" for findings/jobs. **Note the tension with §2 Decision 1 + §4**: findings are graph nodes (§4) but live in a *separate* DB from the transaction store, so the "graph is a view over one store" model would have to join across DB files — not yet reconciled in code. Foreign/unstamped files are refused, not migrated (`history/schema.rs:205-219`). |

---

## §4 — Entity Graph & Pivot

| Feature | Spec § | Status | Code references | Notes/divergences |
|---|---|---|---|---|
| Everything is a **node** (nmap host, open port, ffuf endpoint, param name/value, cookie, JWT, cred-from-nxc, finding, insertion point) | §4 | **Missing (no node/graph type)** | No graph/node module exists (`grep` for graph node types = none). Fragments only: Sitemap nodes `sitemap/mod.rs` (path + params); insertion points `insertion/mod.rs` `InsertionPoint`; findings `findings/model.rs`; services/jobs `actions/`, `jobs/`, `assets/` | There is **no unified node abstraction and no typed-edge graph**. The spec's node kinds exist as *disconnected, feature-local structures*, not as nodes in one graph. |
| Entity graph as derived view over the store | §4/§2 | **Partial** | `sitemap/mod.rs:1-49` (doc: tree of path nodes derived from `entries`; params per node; `SiteMap::path` ↔ `HistoryQuery::path_prefix`) | **Only the Sitemap** realizes "derived view over the store," and only for host/path/param aggregation. It is a genuine query-layer view (no second store), which is the right pattern — but it covers one slice of one node kind, not the graph. |
| Typed edges; **finding → request is one edge type** | §4 | **Partial / Divergent** | `findings/model.rs:201-235` `OriginKind{History,Recast,Ritual,Oracle,ScanIssue,Service,Job}` + `Origin{kind, reference:String}` | The finding→request link exists only as **provenance metadata** (a kind + a free-text `reference` like `"#42"`), stored in the findings DB — not as a typed edge in a graph over the transaction store. No other edge types are modelled. No `parent_id`/`origin_ref` edges on transactions (see §3). |
| Insertion point as a node (shared model, rule 7) | §4/F1 | **Partial** | `insertion/mod.rs` `InsertionPoint` (byte range + `Encoding`), `InsertionPoints` validated set, `from_selection`, `discover`/`discover_with` | The shared insertion-point model exists and is reused by Ritual (and reserved for Scanner), satisfying CLAUDE.md rule 7. But it is an **in-memory per-request model**, not a persisted graph node with edges. |
| **Pivot anywhere → anywhere** (stand on a node, one keypress → every sensible next action) | §4 | **Missing** | nearest: `actions/` service-action registry (`actions/mod.rs`) offers "Run ▸" tool rows for an imported *service* | No general node-to-node pivot exists. `actions` is a service→tool launcher (S3), scoped to services/hosts, not the spec's universal pivot from any node kind. |
| **Reverse enrichment** (auto-annotate a captured request from everything else known — open ports, ffuf hits, JWT `alg=none`) | §4 | **Missing** | none found | No cross-node auto-annotation on capture. |
| **Orchestration from a node** (select node → suggest/fire right tool → pipe results back into the graph) | §4 | **Partial (one direction, no graph)** | `actions/mod.rs` (`ActionRegistry::actions_for`/`prepare`/`approve`), `actions/job.rs`, `jobs/` runner; nxc creds `actions/`/`creds/` | Service→tool orchestration with scope gating and confirmation exists (S3/S4): a service can suggest/fire a vetted tool. But it is anchored on imported services, not arbitrary graph nodes, and results land in the jobs/assets DB — **not piped back as graph nodes/edges** (no graph to pipe into). |

---

## Cross-cutting observations

- **The central bet (Decision 1) holds at the table level**: proxy/Recast/Ritual traffic is genuinely one `entries` table discriminated by `source`, with FTS over all rows — not siloed logs. This is the Burp-differentiator the spec protects, and it is real today for the surfaces that exist.
- **The two load-bearing enablers are absent**: (a) content-addressed/deduped blobs and (b) the `parent_id`/`origin_ref`/`session_id` lineage columns. Without (b) the "graph is a view over the store" model (§2/§4) has no edge substrate; without (a) the resend/mutation economy the spec relies on (scanner/Recast firing near-identical requests) is not realized.
- **Decision 2 (shared send primitive) is not started**: Recast and Ritual are independent engines sharing only `net::Client`; no send-plan type, no send modes, no Recast bound-tab sequence.
- **Scanner and Apprentice are not built** (Scanner = reserved plugin metadata only, `plugin/scanner.rs:1-11`; Apprentice = entirely absent), so two of the four named store producers and most of §4 cannot yet be exercised.
- **DB topology divergence worth flagging**: §2/§4 imply one store the graph views; the code uses **four** separate SQLite files (hxhi/hxfi/hxas/hxoa). Defensible per §3 for non-traffic data, but findings-as-nodes now live outside the transaction store, a reconciliation the spec has not addressed.

## §5 — Scanner: insertion mode, matchers

# Audit B — Scanner: Insertion Mode, Checks & Matchers (spec §5)

Code audited read-only at branch `main`. Spec: `docs/hexe-spec.md` §5 (lines 83–145).
Reviewed design: `docs/design/scanner.md` (Phase H + K hook) — a **reviewed design doc, not code**.
Anything present only in that design doc is marked **DESIGN-ONLY** and counts as Missing in code.

Key finding up front: the **insertion-point model exists and is solid** in `hexe-core`, but it serves
**Ritual** (the attack tool), not a scanner. There is **no scanner engine, no matcher/detector engine,
no calibration, and no insertion-mode reveal UI** in code. The scanner's verdict model lives only in
`docs/design/scanner.md`; the only code artifacts are **reserved metadata traits** in
`crates/hexe-core/src/plugin/scanner.rs` (explicitly "not built, Phase H") and a **placeholder TUI tab**
in `crates/hexe-tui/src/tools/scanner.rs`.

Note: spec §5 and the design doc **diverge on the verdict model itself** (see the DIVERGENT row at the
end): spec says six `matcher`s each `evaluate(ctx) -> Verdict{matched,confidence,evidence,matcher}`; the
reviewed design collapses these into **three `Detector` channels** (Content/Timing/Oob) returning a
three-state `Verdict{Confirmed|Suspected|NotObserved}` via `observe`/`conclude`. The design supersedes the
spec per user decision 2026-11-10 (`scanner.md` §11 q1), but neither is built.

## Insertion mode

| Feature | Spec § | Status | Code references | Notes/divergences |
|---|---|---|---|---|
| Insertion-point model (byte range + encoding) | §5 | Implemented | `crates/hexe-core/src/insertion/mod.rs:91` (`InsertionPoint`), `:247` (`InsertionPoints` validated set), `encoding.rs` | Clean-room, well-tested (`insertion/tests.rs`). This is CLAUDE.md rule 7, shared with Ritual/Scanner. |
| Automatic point discovery | §5 | Implemented | `insertion/discover.rs:69` (`discover`), `:75` (`discover_with`) | Discovers points today — see next rows for coverage. |
| Discover: query param values | §5 | Implemented | `discover.rs:94-103` (`QueryParamValue`) | Value only; valueless `?flag` skipped. |
| Discover: body form param values | §5 | Implemented | `discover.rs:167` (declared UrlEncoded), `:191` (sniffed form) | |
| Discover: cookie values | §5 | Implemented | `discover.rs:121-130` (`Cookie`) | |
| Discover: path segments | §5 | Implemented | `discover.rs:85-93` (`PathSegment`) | |
| Discover: JSON body nodes | §5 | Implemented | `discover.rs:257` (`json_points`): string/number/literal leaf values, named by key | Spec wants `body.json.key` AND value; code points at **values only** (keys not injectable), no json-path. |
| Discover: multipart part bodies | §5 | Partial | `discover.rs:237` (`multipart_points`, `MultipartValue`) | Part *body* only; part name/filename/headers not points. No `body.multipart.*` sub-taxonomy. |
| Discover: header values (incl. custom) | §5 | Partial | `discover.rs:105-120` opt-in via `DiscoverOptions{headers}`; `SKIPPED_HEADERS` `:15` | Header values only when `headers:true`; framing/routing/hop-by-hop + Cookie skipped. No custom-vs-standard distinction (spec `header.value:custom` for 403-bypass). |
| Discover: Host header ("Host injection") | §5 | Divergent | `discover.rs:15` lists `host` in `SKIPPED_HEADERS` (never auto-discovered); selectable via `classify_selection` (`mod.rs:225-240`) only | Spec names `header:Host` as a first-class context (Host injection). Code never auto-offers Host; it is reachable only as a manual Ctrl+I selection, typed `InsertionKind::Header`. |
| Selection → point (Ctrl+I token recognition) | §5 / §9 rule | Implemented | `mod.rs:179` (`from_selection`), `:205` (`classify_selection`) | Recognises token exactly; falls back to `Custom`. Wired to Ritual (`Action::SendToRitual`, `action.rs:250`). |
| **Ctrl-reveal: hover a request, press Ctrl → highlight context-aware points** | §5 | **Missing** | No code. No `insertion::`/`discover`/`InsertionPoint` use in `crates/hexe-tui/src` except Ritual form (`tools/ritual/form.rs`, `mod.rs`). | The spec's hover+Ctrl reveal UI does not exist. The editor has no insertion-point overlay/hover mode. |
| **Dropdown = join (checks ∩ hovered context)** | §5 | **Missing** | none (UNVERIFIED — no checks registry to join against) | Needs both a check registry and the reveal UI; neither exists. |
| **Insertion-point detectors pluggable (same interface as checks)** | §5 | **Missing / DIVERGENT** | `discover_with` is a fixed function, not a trait/registry; `plugin/scanner.rs` defines Check/Detector metadata but **no** insertion-detector surface | Spec requires detectors be pluggable like checks "so the community can add GraphQL/JWT/protobuf". Code hardcodes discovery; the plugin boundary (`plugin/scanner.rs`) reserves checks + verdict detectors but **not** insertion-point detectors. |
| Click point → "quick scan for → path traversal" (+ optional recipe) | §5 | **Missing** | none | No scan-launch-from-point path; Transmuter recipes exist separately. |

## Context taxonomy (spec §5 hierarchical labels, reused for `rewrite` addressing)

| Spec label | Status | Code references | Notes |
|---|---|---|---|
| Taxonomy shape (hierarchical dotted labels) | **Divergent** | `insertion/mod.rs:40` `InsertionKind` is a **flat enum** (`QueryParamValue`, `BodyParamValue`, `Cookie`, `Header`, `PathSegment`, `JsonValue`, `MultipartValue`, `Custom`) | Code has 8 flat kinds, not the hierarchical `a.b.c` scheme. No sub-qualifiers. |
| `path.segment` / `path.full` | Partial | `InsertionKind::PathSegment` (`mod.rs:49`) | segment only; no `path.full`. |
| `param.name` / `param.value` | Partial | `QueryParamValue`, `BodyParamValue` (values) | **names are never points**; spec wants `param.name`. |
| `body.form.name` / `body.form.value` | Partial | form value points (`discover.rs:217`) | value only. |
| `body.json.key` / `body.json.value` (+ json-path) | Partial | `JsonValue` values (`discover.rs:257`) | no key injection, **no json-path addressing**. |
| `body.xml.*` | **Missing** | none | XML body not tokenized for points. |
| `body.multipart.*` | Partial | `MultipartValue` (part body) | only part body; no `.name`/`.filename`/`.headers`. |
| `header.name` / `header.value` (+ `:custom`/`:standard`/`header:Host`) | Partial | `Header` (`mod.rs:48`), discover `:105` | value only, **no name points, no `:custom`/`:standard`/`:Host` qualifiers**. |
| `cookie.name` / `cookie.value` | Partial | `Cookie` (value) | value only; no `cookie.name`. |
| `jwt.claim` | **Missing (DESIGN/later)** | none | spec: "later, via plugins". |
| `graphql.field` | **Missing (DESIGN/later)** | none | spec: "later, via plugins". |
| `protobuf.field` | **Missing (DESIGN/later)** | none | spec: "later, via plugins". |
| Taxonomy reused as `rewrite` addressing scheme (§6) | **Missing** | none | No rewrite/addressing consumer of `InsertionKind`; `InsertionPoint.name` is display text (`path[n]`, key name), not a stable address. |

## Matchers / detection contract (`evaluate(ctx) -> Verdict`)

| Feature | Spec § | Status | Code references | Notes/divergences |
|---|---|---|---|---|
| Matcher engine (`evaluate(ctx) -> Verdict`) | §5 | **Missing** | **UNVERIFIED** — no matcher type, no `evaluate`, no `ctx` struct anywhere in `crates/*/src` | Spec's `ctx={baseline,controls[],test,payload,insertion,timing,oast[]}` and `Verdict{matched,confidence,evidence,matcher}` are absent from code. |
| `reflect` matcher | §5 | **Missing** | none in code; closest is DESIGN `ContentDetector` (`scanner.md:305`) | A passive reflection *check* is only listed as a future built-in in the design (`scanner.md:643`). Plugin demo (`plugin/demo.rs`) is a header-scan demo, not a matcher. |
| `signature` matcher | §5 | **Missing** | none | DESIGN-ONLY (Content/error-signature, `scanner.md:305,313`). |
| `diff` matcher | §5 | **Missing** | none | DESIGN-ONLY (content length/marker delta). |
| `time` matcher | §5 | **Missing** | none | DESIGN-ONLY `TimingDetector` (`scanner.md`; `plugin/scanner.rs:85`). Timings plumbed (`net::Client` `Timings`) but unused for detection. |
| `callback` matcher (reads Oracle/OAST) | §5 / §9 | **Missing (engine)** | OAST tool exists (`hexe-core/src/oast/`); no matcher consumes it | DESIGN-ONLY `OobDetector` (`plugin/scanner.rs:91`, `scanner.md:318`). OAST correlation infra is built; the detection link is not. |
| `anomaly` matcher | §5 | **Missing** | none | DESIGN-ONLY. |
| `Verdict` type (`{matched,confidence,evidence,matcher}`) | §5 | **Missing / DIVERGENT** | DESIGN `scanner.md:209` `Verdict{Confirmed\|Suspected{score}\|NotObserved}` + `VerdictEvidence` `:234` | Neither in code. Design's Verdict shape differs from spec's (see DIVERGENT row below). Code only has unrelated `plugin::scanner::{Confidence,IssueMeta}` reserved metadata (`plugin/scanner.rs:96,109`). |

## Calibration & matcher expression

| Feature | Spec § | Status | Code references | Notes/divergences |
|---|---|---|---|---|
| Mandatory calibration (baseline + 1–2 benign controls before payloads) | §5 | **Missing** | none in code | DESIGN has `Baseline` in `VerdictEvidence` (`scanner.md:237`) and a baseline cache (`scanner.md:473`), but no control-request calibration is implemented. #1 spec correctness requirement — absent. |
| Matcher **expression** (`[check.detect] mode=any\|all`, `[[detect.of]]`, weights) | §5 | **Missing** | none | No TOML schema, no check definition parsing, no weighted blend. DESIGN sketches escalation order (`scanner.md:313`) but not the any/all weighted expression. |
| Weighted confidence blend / finding ranking by weight | §5 | **Missing** | none | DESIGN `Confidence`/`Certainty` three-states exist on paper only. |

## Scanner engine itself

| Feature | Spec § | Status | Code references | Notes/divergences |
|---|---|---|---|---|
| `hexe_core::scanner` engine module | §5/§6 | **Missing** | No such module. Only `crates/hexe-core/src/plugin/scanner.rs` (`plugin/mod.rs:47`), which states "The scanner engine is not built (Phase H)" (`plugin/scanner.rs:5`). | Reserved metadata only: `ScanClass`, `CheckMeta`, `DetectorMeta`, `DetectorKind`, marker traits `ContentDetector`/`TimingDetector`/`OobDetector`. No runnable engine. |
| TUI Scanner tab | §5 | **Missing (placeholder)** | `crates/hexe-tui/src/tools/scanner.rs:1` ("placeholder panes until H1") | Two empty panes ("Scan tasks", "Issues"); no logic. |
| `check` single/sequence model (§6) | §6 | **Missing** | none (DESIGN `scanner.md:143` `PassiveCheck`/`ActiveCheck`) | Out of §5 scope but confirms no check framework exists. |
| Scan runner (producer/workers/coordinator) | §5 (design) | **Missing / DESIGN** | DESIGN reuses Ritual `runner.rs` shape (`scanner.md:58`) | **`crates/hexe-core/src/ritual/runner.rs` is the Intruder-style attack runner, NOT the scanner check/matcher framework.** Ritual consumes the same `InsertionPoints` but has no detection/verdict layer — it reports raw results, grep rules only (`ritual/grep.rs`). |
| `actions/scan.rs` | — | n/a | `crates/hexe-core/src/actions/scan.rs:1` | **Not the §5 scanner.** This is "Scan with nmap…" (L9) launching external nmap profiles. Named "scan" but unrelated to checks/matchers. |

## Cross-cutting DIVERGENT flags (both sides disagree)

| Topic | Spec says | Design/code says | Code ref |
|---|---|---|---|
| Verdict model | 6 `matcher`s, each `evaluate(ctx)->Verdict{matched:bool,confidence,evidence,matcher}` | 3 `Detector` channels (Content/Timing/Oob), `observe`/`conclude`, `Verdict` = three-state `Confirmed\|Suspected{score}\|NotObserved` | `scanner.md:209,264`; `plugin/scanner.rs:56` (`DetectorKind` = 3 channels) |
| Term "oracle" | spec renames matcher's old "oracle" → `matcher` | design/code rename verdict component → `Detector`; "Oracle" reserved for OAST | `plugin/scanner.rs:8`, `scanner.md:65` |
| Insertion kinds | hierarchical extensible dotted taxonomy | flat 8-variant enum, names are display strings | `insertion/mod.rs:40` |

Both the spec and the reviewed design agree the engine is unbuilt (Phase H); the divergence above is in the
*target* model, so whoever builds it must reconcile spec §5 with `scanner.md` first.

## §6, §8 — Checks, send plans & Recast

# Audit slice C — Checks (single & sequence), Send plans, Recast

Spec: `docs/hexe-spec.md` §6 (Checks: Single & Sequence; Send plans) and §8 (Recast).
Code audited read-only on branch `main`. Status ∈ {Implemented, Partial, Missing, Divergent}.
`UNVERIFIED` = no code found to confirm.

## Summary

- **No check engine exists.** The only artefacts for §6 are *reserved, metadata-only*
  plugin surfaces (`plugin::scanner::CheckMeta`, detector traits) with an explicit
  "there is no engine to drive them yet" comment; the scanner is deferred to Phase H.
  There is no `kind = single|sequence` model, no TOML check loader, no step/detect/
  capture/rewrite machinery, no send-plan type.
- **Recast is single-cast only** (the Repeater). It sends exactly one tab's request
  through `net::Client`. There is no tab binding, no bound-group sequence, no four
  send modes, no capture/rewrite (`{{csrf}}`) passing between tabs.
- **No shared send-plan primitive.** HTTP *sending of one request* is shared once
  (`net::Client::send`, consumed by both Recast and Ritual). But the spec's send-plan
  abstraction (`parallel`+`sync`, `repeat`+`rate`; modes `single` / `sequence.shared_conn`
  / `sequence.multi_conn` / `parallel.single_packet`) does not exist as a type or
  engine. Ritual's attack runner has adjacent-but-different volume controls
  (`concurrency`, `Delay`, `reuse_connections`); there is no synchronized
  single-packet/last-byte race anywhere in the tree.

## §6 — Checks: Single & Sequence

| Feature | Spec § | Status | Code references | Notes/divergences |
|---|---|---|---|---|
| Check model with `kind = "single" \| "sequence"` discriminator | §6 | **Missing** | `crates/hexe-core/src/plugin/scanner.rs:33` (`CheckMeta`) | `CheckMeta` is reserved registration *metadata* (id/name/class/default_enabled/api_version) only; module header (`scanner.rs:1-12`) states "The scanner engine is not built (Phase H)… there is no engine to drive them yet." No `kind` field, no single/sequence concept. |
| `single` = degenerate one-step sequence; one execution path | §6 | **Missing** | — | No check/sequence engine of any kind. **UNVERIFIED** that any shared execution path exists. |
| Any check TOML model / loader | §6 | **Missing** | — | No `[check]` TOML schema or deserializer found. Recipe TOML (`recipe/`, §7) exists but is payload-transform only, unrelated to checks. |
| Sequence: ordered steps | §6 | **Missing** | — | No `[[check.step]]` type. Ritual's `AttackPlan` (`ritual/attack.rs`: Sniper/Pitchfork/Cluster-bomb) orders *payload assignments across one request*, not multi-step request sequences. |
| Step `source = "insertion" \| "template"`; exactly one insertion step | §6 | **Missing** | `crates/hexe-core/src/insertion/` (insertion-point model, F1) | Insertion-point model exists and is shared with Ritual, but there is no step/source concept layered on it. |
| `detect.on` naming a step's response; matcher | §6 | **Missing** | `crates/hexe-core/src/plugin/scanner.rs` (`DetectorMeta`, `ContentDetector`/`TimingDetector`/`OobDetector` traits, `DetectorKind`) | Only reserved marker traits (no body). No matcher engine, no `detect.of`/signature/diff evaluation. (Ritual `grep.rs` flags responses but is display/result-row only — see capture row.) |
| Capture (`regex`/`json`/`header`) → later `{{name}}` | §6 | **Missing** (partial analog) | `crates/hexe-core/src/ritual/grep.rs:1-16` (`GrepExtract`, `ExtractRule`) | Ritual grep-extract pulls values from each attack response for *result-row display only* (capped lossy UTF-8); extracted values are **not** fed into any later request. No json/header capture modes; no variable binding. Closest existing code, but not the capture→rewrite mechanism. |
| `rewrite.point` using context taxonomy as addressing (`body.form.csrf`) | §6 | **Missing** | context taxonomy spec at `docs/hexe-spec.md:93`; insertion model `crates/hexe-core/src/insertion/` | No rewrite step; taxonomy-as-addressing for patching captured tokens not implemented. **UNVERIFIED** whether the context taxonomy itself is implemented beyond insertion points (out of slice scope). |
| Shared cookie jar across steps (opt-out) | §6 | **Missing** | — | No cross-request/cookie-jar session state in Recast or Ritual send paths. |
| Variable namespace `{{target.host}}` / `{{payload.raw}}` / `{{payload.transformed}}` / `{{capture}}` | §6 | **Missing** | Recast `template.rs` uses `{host}`/`{origin}` style placeholders for *tool/target naming*, not step variables | No `{{…}}` step-variable substitution engine. `payload.transformed` concept exists only as Ritual's `Processor` output (`ritual/process.rs`), not as a referenceable variable. |
| Required capture → `inconclusive` verdict | §6 | **Missing** | — | No verdict model (no check engine). |
| Calibration (`calibrate`, `control_samples`, `max_requests`) | §6 | **Missing** | — | No calibration/control-sample logic. |

## §6 — Send plans (the shared primitive, `[locked]`)

| Feature | Spec § | Status | Code references | Notes/divergences |
|---|---|---|---|---|
| Send-plan type shared by Recast + scanner | §6 | **Missing** | base send shared at `crates/hexe-core/src/net/client.rs:253,337` (`Client::send`) | The *single-request* send is implemented once in `net::Client` and consumed by both `recast/engine.rs:21` and `ritual/runner.rs:56`. But there is **no `SendPlan`/send-mode abstraction** above it (grep across tree for `SendPlan`/`send_plan` = none). So base sending is shared; the spec's send-plan primitive is not. |
| Axis 1: `parallel` + `sync` (simultaneity) | §6 | **Missing** (partial) | `ritual/runner.rs:94` `AttackOptions.concurrency` (1..=`MAX_CONCURRENCY`), worker pool `runner.rs:16,1141` | Ritual runs N requests concurrently via a worker pool (volume parallelism), but workers start independently — **no `sync` barrier**, no simultaneity guarantee. Not the spec's `parallel`. |
| `sync = "single_packet" \| "last_byte"` (race sync) | §6 | **Missing** | — | No single-packet/last-byte synchronization anywhere (`grep single_packet\|last_byte` finds only an unrelated terminal decode local and test `Barrier`s). **DIVERGENT risk**: the headline race feature is absent. |
| Axis 2: `repeat` + `rate` (volume/throughput) | §6 | **Missing** (partial) | `ritual/runner.rs:77` `Delay` (`None`/`Fixed`/`Random{min,max}`) | `Delay` spaces request *starts* (a rate approximation), and payload-set size gives repeat-like volume. But there is no `repeat`/`rate` (req/sec) field pair on any shared plan; it is Ritual-internal attack config only. |
| Send mode `single` | §6 / §8 | **Implemented** (Recast) | `crates/hexe-core/src/recast/engine.rs:302` (`RecastEngine::send(set, tab)`) | Single-request cast of one tab works. This is the Repeater. |
| Send mode `sequence.shared_conn` | §6 / §8 | **Missing** | connection reuse exists: `ritual/runner.rs` `reuse_connections`, `net::Connection` (`client.rs:147`, `is_reusable` `:324`) | Keep-alive reuse exists at the connection layer, but there is no multi-step "sequence over one connection" send mode. |
| Send mode `sequence.multi_conn` | §6 / §8 | **Missing** | `net::Client::connect` (`client.rs:187`) can open fresh connections | Primitive exists; no sequence mode consuming it. |
| Send mode `parallel.single_packet` (race) | §6 / §8 | **Missing** | — | Not implemented (see `sync` row). |

## §8 — Recast

| Feature | Spec § | Status | Code references | Notes/divergences |
|---|---|---|---|---|
| Repeater-equivalent single cast | §8 | **Implemented** | `recast/mod.rs`, `recast/engine.rs:302` (`send`), `recast/tab.rs` (`RecastTab`, `TabOptions`, `SendSpec`), `recast/set.rs` (`RecastSet`); TUI `crates/hexe-tui/src/tools/recast/` | Full single-tab Repeater: editable request draft, per-tab target, send history + cursor, protocol/redirect/`Content-Length` options, curl import/export, smart paste. Sends one request via shared `net::Client`. |
| Bind multiple request tabs into a group | §8 | **Missing** | — | `grep -ni bind\|bound` over `recast/` and TUI recast = only unrelated hits (Ctrl+W keybind, TcpListener::bind in tests). No bound-group model. |
| Four send modes on Recast | §8 | **Missing** | — | Only `single` cast exists (above). No sequence.shared_conn / sequence.multi_conn / parallel.single_packet selector in core or TUI. |
| Capture/rewrite passing `{{csrf}}` between bound tabs (= sequence step engine minus payloads/detect) | §8 | **Missing** | — | The shared step engine the spec says Recast and the scanner both consume ("Binding is implemented once") **does not exist**; neither consumer has it. |
| Race / parallel from Recast | §8 | **Missing** | — | No race send from Recast. |

## Cross-cutting divergences / flags

- **DIVERGENT (architecture intent vs. reality):** Spec §2 Decision 2 and §6/§8 lock a
  *single shared step/send primitive* ("Binding is implemented once; Recast and the
  scanner both consume it"). In code, the only shared thing is `net::Client`'s
  single-request send; the step engine and send-plan abstraction are unbuilt, so the
  "implemented once, consumed twice" design is not yet realized. This is consistent
  with the scanner being Phase H / post-launch (see `plugin/scanner.rs` header and
  `docs/design/scanner.md`), i.e. **planned-not-built**, not a contradiction — but any
  roadmap must note that Recast's binding/sequence modes are gated on building this
  shared engine, which does not exist today.
- **Single-packet race (the primary "reason to switch" race feature)** is entirely
  absent from the tree — no sync barrier, no last-byte hold. Flag for roadmap priority.
- Ritual's `concurrency`/`Delay`/`reuse_connections` are the nearest existing volume/
  parallelism knobs but live inside the attack runner, not a reusable send plan; if the
  shared primitive is built later, these should likely be refactored onto it to avoid a
  second send path (currently Ritual and Recast each drive `net::Client` directly).

## §7, §9, §10 — Transmutations, Oracle/OAST & Canary

# Audit slice D — Transmutations & Recipes (§7), Oracle/OAST (§9), Canary (§10)

Audited against `docs/hexe-spec.md` §7, §9, §10. Read-only; no code changed.
Status ∈ {Implemented, Partial, Missing, Divergent}. Citations are
`path:line` or symbol; unconfirmed facts are marked **UNVERIFIED**.

## §7 — Transmutations & Recipes

| Feature | Spec § | Status | Code references | Notes/divergences |
|---|---|---|---|---|
| Transmutation = pure deterministic `bytes -> bytes` transform | §7 | Implemented | `crates/hexe-core/src/transmuter/mod.rs:108` (`enum Transform`), `:154` (`CATALOG`); module doc: "Every transform maps bytes to bytes and never panics" | Clean bytes→bytes model; decoders return typed `DecodeError`. serde-serialisable so chains persist. |
| `url_encode` (mode all / special) | §7 | Implemented | `transmuter/mod.rs` `UrlEncode{mode}`, `UrlEncodeMode::{KeyChars,NonUnreserved,AllChars}` (`:48`) | Three modes; spec's "all"=`AllChars`, "special"≈`KeyChars`. Superset. |
| `html_entity` | §7 | Implemented | `HtmlEncode{mode}` + `HtmlEncodeMode` (`:76`); `transmuter/html.rs` | KeyChars/NonAscii/AllChars. |
| `hex` | §7 | Implemented | `Transform::HexEncode`/`HexDecode`; `transmuter/hex.rs` | |
| `unicode_escape` | §7 | Implemented | `UnicodeEscape{mode}`, `UnicodeEscapeMode` (`:89`); `transmuter/unicode.rs` | `\uXXXX`, surrogate pairs. |
| `base64` | §7 | Implemented | `Base64Encode{variant}`, `Base64Variant` (4 variants, `:60`); `transmuter/b64.rs` | |
| `case` (mode; **seed if stochastic**) | §7 | Divergent / Partial | Cauldron ops only: `ops/upper_case.rs`, `ops/lower_case.rs`, `ops/case.rs` (`REGISTRY` `ops/mod.rs:280`). No `Transform::Case`. | Only deterministic upper/lower. **DIVERGENT:** no stochastic random-case op exists, so the spec's seed-reproducibility requirement is moot/unimplemented. `case` is not a transmutation, only a recipe op. |
| `prepend` | §7 | Missing | Not in `Transform` nor `ops/REGISTRY`. (`ritual/process.rs:57` prepend is **Ritual payload processing**, a different layer.) | No transmutation/recipe prepend op. |
| `append` | §7 | Missing | Not in `Transform` nor `ops/REGISTRY`. (`ritual/process.rs:59` is Ritual, not §7.) | |
| `replace` | §7 | Partial / Divergent | `ops/find_replace.rs` (`find-replace`, `regex::bytes`) — recipe op only, not a `Transform` | Present in Cauldron recipes as `find-replace`; not in the Transmuter `Transform` catalog. Name differs from spec's `replace`. |
| `null_pad` | §7 | Missing | Absent from both `Transform` and `ops/REGISTRY` | No null-padding op anywhere. |
| Recipe = saved ordered chain of transmutations | §7 | Implemented | `crates/hexe-core/src/recipe/mod.rs` (`Recipe`, `RecipeOp`), runner `recipe/run.rs` (enabled ops in order, `steps`) | Chain + per-op enable/disable + runner implemented. |
| Recipe over the scanner's `recipe.steps` (shared) | §7/§5 | Missing/UNVERIFIED | Recipe runs over `crate::ops::Operation`; no scanner/matcher engine exists (see §9 row) | Scanner side not built, so the "same `recipe.steps`" reuse is unrealised. |
| Recipe TOML shape `id=` + `[[steps]] op=` | §7 (example) | Divergent | `recipe/mod.rs` — **JSON** format v1: `version`,`name`,`operations[]` with `op`/`args`/`enabled` (`deny_unknown_fields`); CyberChef import supported | **DIVERGENT from spec example:** on-disk is JSON (Cauldron, `docs/ux/cauldron.md`), not TOML `[[steps]]`; key is `operations` not `steps`, and there is no `id` field. |
| Sharing `gzip(toml)→base64→hexe:transmutation:v1:` / `hexe:check:v1:` | §7 | Missing | No `hexe:transmutation`/`hexe:check`/`:v1:` string anywhere (grep of `crates/**.rs`); sharing is file `export`/`import` only (`recipe/library.rs:185,383`) | Typed-prefix clipboard share format does not exist. Neither recipe nor check sharing-string implemented. |
| Live payload workbench tab ("CyberChef-in-terminal") | §7 | Implemented | `crates/hexe-tui/src/tools/transmuter/mod.rs:1` (G2 stacked-panel live chain, Smart decode, JWT) | Panel-stack live chain rather than an explicit named-recipe chain editor, but the workbench intent is met; recipes are the separate Cauldron tool. |
| v1 scope = payload-only (no request-structure mutation) | §7 | Implemented | All transforms/ops are `bytes -> bytes`; no content-type/body-rewrap op present | Consistent with the locked v1 scope. |

## §9 — Oracle (OAST / self-hosted collaborator)

| Feature | Spec § | Status | Code references | Notes/divergences |
|---|---|---|---|---|
| Self-hosted **DNS + HTTP interaction listener (server)** | §9 | Missing | No server crate: workspace `members = ["crates/hexe-core","crates/hexe-tui"]` (`Cargo.toml`). `hexe-oracle` (K3) is **planned only** — referenced in `oast/mod.rs` doc ("K3 (`hexe-oracle`)") and `store/correlate.rs`, no implementation | **The headline "self-hosted, no third party" differentiator ships no server.** Only a client exists. |
| Interactsh backend (K2) | §9 | Implemented | `crates/hexe-core/src/oast/interactsh/{mod.rs,wire.rs,crypto.rs}` (~2298 LOC) | A **client** of an interactsh server (public or user-self-hosted third-party server), not hexe's own server. This is the real "self-hostable" path today. |
| Client model / payloads / polling / persistence (K4) | §9 | Implemented | `oast/mod.rs` (`SecretKey`, `CorrelationId`, `Payload`, `OastClient`, `OastBackend`), `oast/poller.rs`, `oast/store.rs`, `MemoryBackend`, `DisabledBackend` | Keys, local collision-free payload ids, poll+dedup+persist, restore-after-restart all present. |
| Incoming token correlates to exact check + insertion point | §9 | Partial | `oast/key.rs:26` correlation tag `b"hexe-oast-correlation-v1\0"`; `oast/store/correlate.rs` ties payload ids ↔ interactions; payload notes carry `Ritual #N · request M` | Correlates to the **Ritual request/insertion point** via stored notes; correlation to a *scanner check* is unrealised because no check/matcher engine exists. (Note: tag is now `hexe-oast-correlation-v1`, de-hexe'd — CLAUDE.md's "kept `trawl-`" no longer holds post de-hexe rename.) |
| Consumed by `callback` matcher (§5) | §9/§5 | Missing | No matcher engine: `findings/` has no `Matcher`/`Verdict`/`callback`; `crates/hexe-tui/src/tools/scanner.rs` is a 54-line stub | The §5 `callback` matcher that reads Oracle is not built. |
| Oracle tool UI (interactions / payloads / off views) | §9 | Implemented | `crates/hexe-tui/src/tools/oracle/{mod.rs,api.rs,render.rs,table.rs,text.rs}` (K5/K6/K7) | Interactions table, payloads view, off/teaching pane, privacy notice, server-status strip; hostile-content escaping. |
| Canary token doubling as Oracle payload | §9/§10 | Missing | Depends on Canary (§10), which does not exist | Cross-link cannot exist without §10. |

## §10 — Canary

| Feature | Spec § | Status | Code references | Notes/divergences |
|---|---|---|---|---|
| Canary feature (any code at all) | §10 | Missing | **No `canary` module or file** (`find` for `*canary*` dir/file: none); no `cnry_` prefix, no `CanaryToken`/"Canary tab" symbols in `crates/**.rs`; not in `PROJECT_CHECKLIST.md` | Entirely unimplemented. The ffuf/session "canary" grep hits are unrelated reserved-marker strings, not §10. |
| High-entropy `cnry_` tokens, named/labelled | §10 | Missing | No `cnry_` anywhere | — |
| Canary tab finding token across ALL surfaces (proxy/recast/scanner/apprentice) | §10 | Missing | No implementation | Would ride the single transaction store (§2–3), but no consumer exists. |
| Transmutation-aware match set (defaults preset + saved chains; records which form matched) | §10 | Missing | No implementation | Transmuter/recipe engine (§7) exists and could feed it, but no wiring. |
| Two-tier matching: ONE Aho-Corasick automaton on insert; ad-hoc → retroactive scan then promote | §10 | Missing | **No `aho-corasick` dependency** (`Cargo.toml` / crate manifests); no insert-time matcher | Neither indexed nor retroactive path exists. |
| Reverse matching [v2] | §10 | Missing | — | Deferred in spec; also absent. |

## Summary of divergences flagged

- **DIVERGENT (§7 recipe format):** on-disk recipes are JSON v1 (`operations`/`op`/`args`/`enabled`, Cauldron), not the spec's TOML `[[steps]] op=` with `id`.
- **DIVERGENT (§7 case op):** no stochastic random-case transmutation; only deterministic upper/lower recipe ops — the spec's seeded-reproducibility requirement is unimplemented because the stochastic op itself is absent.
- **Missing §7 ops:** `prepend`, `append`, `null_pad` (none); `replace` exists only as the Cauldron `find-replace` recipe op, not as a Transmuter `Transform`.
- **Missing §7 sharing:** no `hexe:transmutation:v1:` / `hexe:check:v1:` typed-prefix share format; sharing is file export/import only.
- **Missing §9 server:** no self-hosted `hexe-oracle` DNS+HTTP listener — only an interactsh client. The "no third party to trust" reason-to-switch is not yet delivered in-tree.
- **Missing §9 matcher:** no `callback` matcher / scanner engine to consume Oracle hits.
- **Missing §10 entirely:** no Canary code of any kind.

## §1, §11, §12 — Apprentice, vision & lexicon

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
| **Recast** (Repeater equiv; bound-tab sends) | §12 | Implemented (name) | `recast/` (`template.rs`, `persist.rs`), `tools::recast` | Meaning matches (`CastRequest`). |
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
