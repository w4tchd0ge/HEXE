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
