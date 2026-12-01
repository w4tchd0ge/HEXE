# HEXE — Entity graph & pivot reference (audit Phase 2)

*As of 2026-11-14. Functional reference for the entity graph, pivot,
reverse-enrichment and orchestration-from-node (`docs/hexe-spec.md` §4).
Citations are `path/file.rs:line` on branch `main` or **UNVERIFIED**; rows are
**EXISTING** or **NEW-PER-SPEC**.*

Companion: the graph is defined as a **view over the transaction store** — see
`storage.md`. Spec §2: *"the entity graph is a view, not a system… hosts, params,
cookies, JWTs, findings, insertion points are derived nodes over the transaction
store; `parent_id` and `origin_ref` columns are its edges. Build the store well
and the graph is a query layer."*

**Headline status (updated 2026-11-14, M9b): the derivation layer AND its UI
are BUILT.** `hexe_core::graph` is an **on-demand pure view** (D0.2: no
materialized graph table): nodes, typed edges, pivots and reverse enrichment
are derived by querying the one converged store (F5) at call time. The TUI
reaches it off the UI thread through `EngineHandle::graph()` →
`EngineNotice::Graph`. **Built (M9):** node/edge/pivot model, per-kind node
derivation, the typed edges, `pivots(node)`, reverse enrichment. **Built
(M9b):** the **pivot popup** (`graph::pivots` leading the context menu's first
section on Proxy/Logger rows, Findings, Target hosts/services — `ToolView::
graph_node`), the **Target › Graph view** (`View::Graph`, focused node +
neighbour groups + enrichment + breadcrumb), the **reverse-enrichment panel**
(in the Graph view's focused request), and **cred nodes** populated from the
project keychain references. `GraphApi` is no longer `#[allow(dead_code)]`.
**Built (M9c-A, QA-1213): orchestration-from-node.** A host/service node's
Orchestrate menu offers concrete `PivotAction::Orchestrate` rows — one per
**matching, available** service action, mapped by the *existing*
`ActionRegistry::matching` and filtered by the Run ▸ availability probe
(`graph::Orchestration { registry, availability }`, attached off-thread in
`GraphApi::spawn` via `build_orchestration`). Selecting one fires it through
the **ordinary** Target › Services Run ▸ path (`AppRequest::OrchestrateRun` →
`Target::orchestrate_with` → `RunRows::run_action_by_id` → prepare →
scope-confirm → argv-review → job); no second runner. Results ingest into the
asset/findings stores, which are graph nodes, so new ports/creds/endpoints show
as neighbours on the next derivation (the graph stays a pure view). Out-of-scope
hosts are never offered the pivot (`orchestrate_allowed`) and a fired run still
hits the scope-override confirm.

**Built (M9c-B, QA-1215/1243/1244/1246/1266): entity-graph polish.** Body-param
nodes — JSON body keys (`body.json.*`) join url-encoded/multipart
(`body.form.*`) as `CarriesParam` nodes, and the bare `ParamName` "appeared-in"
(neighbours, pivot count, Logger filter) plus the param enrichment cross-ref are
**body-aware** (`appeared_in(…, search_bodies)`; cookies stay heads-only),
capped the same way (QA-1215); **editor-token pivot** — `graph::node_for_selection`
maps a request-editor selection to a param/cookie/value node, wired into Proxy
and Recast `graph_node()` (QA-1244); **Proxy request-detail enrichment** —
`graph().enrich(id)` → `GraphReply::Enrich` feeds a muted `derived · …` line
above the Proxy request editor (QA-1246); **pivot group headers**
(`menu::Entry::Header`, one per `PivotGroup`) and **clickable breadcrumbs**
(`GRAPH_CRUMB` hit → `GraphView::go_to_depth`) (QA-1266); **wide 3-column Graph
layout** at ≥120 cols with a focused node (breadcrumb/node+facets · neighbour
list · detail/enrichment), stacked below (QA-1243).

**Deferred (post-M9c, QA-1370..1375):** auto-suggesting orchestration without a
click; chaining multiple tools; an in-flow credential picker; a full visual
node-link canvas; selecting the exact Findings row from an `OpenFinding` pivot;
a Recast request-detail enrichment readout (the `enrich` call is shared, not yet
surfaced there).

## 0. BUILT — `hexe_core::graph` (M9, on-demand pure view)

| Symbol | Cite | Contract |
|---|---|---|
| `NodeId` / `NodeKind` / `Node` | `graph/node.rs` | typed handle per node kind (request, host, service, endpoint, param name, param **value**, cookie, JWT, cred, finding, insertion point, session); `NodeId` keys back into a stored row — **no node is a new source of truth**. |
| `EdgeKind` / `Edge` / `EdgeGroup` / `Neighbors` / `Count` | `graph/edge.rs` | typed relations (`ResendOf`/`ResentAs` lineage, `ProducedBy`/`AlsoProduced` `origin_ref`, `OnHost`, `HasService`, `RequestTo`, `AppearedIn`, `CarriesParam`/`CarriesCookie`, `DecodesAsJwt`, `HasFinding`/`FindingOf`, `SameSession`, `HasCredential`, `HasInsertionPoint`, `OfParam`, `OnRequest`). `Count::{Exact,AtLeast}` carries the bounded `N+` total. "finding → request is just one edge type." |
| `Pivot` / `PivotAction` / `PivotGroup` / `HistoryFilter` | `graph/pivot.rs` | data-only "every sensible next action", grouped Send/Scan/Related/Evidence/Enrich/Orchestrate (menu-layout §7.2); the TUI maps `PivotAction` onto navigation/send-to-tool. |
| `Enrichment` / `Annotation` / `AnnotationKind` | `graph/enrich.rs` | reverse enrichment (first cut): open ports on the host, param cross-refs, a JWT-decoding cookie, lineage — derived on demand, **no insert-time writes**. |
| `Graph` + `Caps` + `CredRef` | `graph/derive.rs` | the derivation layer: `node`/`neighbors`/`pivots`/`facets`/`enrich`, each a bounded query over the store. `Caps` (neighbour sample, count probe, param cap, findings scan) keep a pivot over a 100k-row store from hanging the UI (reports `cap+` instead of a full count). Scope gates Orchestrate pivots and host enrichment. |
| `HistoryQuery::{parent_id,origin_ref,session_id}` | `history/query.rs` | new lineage/producer/session filters over the F1/F5 indexes (`entries_parent_id`/`entries_origin`/`entries_session`) the graph derives edges from. |
| `EngineHandle::graph()` / `GraphApi` / `EngineNotice::Graph` | `engine/graph.rs`, `engine/notice.rs` | off-thread (rule 5) request-id boundary: `focus`/`pivots`/`roots` build a `Graph` over the project stores + scope (and keychain cred refs, M9b) on a spawned task and answer with `GraphReply`. |

## 0b. BUILT — the entity-graph UI (M9b)

| Symbol | Cite | Contract |
|---|---|---|
| `ToolView::graph_node() -> Option<NodeId>` | `tools/mod.rs` | the node the tool's current selection stands on; wired on Proxy HTTP-history rows, Logger rows, Findings rows, and Target Services hosts/services (and the Graph view's own standing node). The app resolves it under the cursor (`point_at` has moved the selection there). |
| `Action::PivotOpen` / `Action::Pivot(Box<PivotAction>)` | `action.rs` | `graph.pivot_open` (`.` on list panes) opens the context menu led by the node's pivots; `graph.pivot` is the runtime row the popup builds (not bindable, palette-exempt). |
| `menu::pivot_entries` / `Menu::prepend` | `menu.rs` | the pivots as the menu's **first section** (menu-layout §7.2), grouped Send/Scan/Related/Evidence/Enrich/Orchestrate with `Count` chips; a muted `loading…` row until `EngineNotice::Graph` arrives, then `refresh_menu` folds in the rows. |
| `AppState::{pivot, pending_pivots}` / `run_pivot` / `complete_pivot` | `app.rs` | the open menu's pivot request + state; `run_pivot` maps `PivotAction` onto navigation (`ShowGraphNode`/`ShowLoggerFilter`), `SendToTransmuter`, or an off-thread `load_history` that finishes in `complete_pivot` (Send to Recast/Ritual/Comparer, Open request). |
| `target::graph::GraphView` / `View::Graph` | `tools/target/graph.rs`, `tools/target/mod.rs` | the Target › Graph view (menu-layout §7.3): a scrollable list of the focused node's typed neighbours grouped by `EdgeKind` with `Count` chips, reverse-enrichment lines, a breadcrumb trail, drill-in (`Enter`) / back (`Esc`/`Left`) / forward, facet counts; pure render + `HitTarget::Row` hit-test. `roots()` on show, `focus()` on drill. |
| `AppRequest::{ShowGraphNode, ShowLoggerFilter}` | `tools/mod.rs` | the app routes a `FocusNode`/`FocusService` pivot to Target's Graph view and a `FilterHistory` pivot to the Logger (via each tool's `receive`). |

---

## 1. EXISTING — derived views & provenance fragments (the pieces a graph would unify)

### 1a. Sitemap — a genuine view over history **EXISTING**
`sitemap/mod.rs`. The one place the spec's "derived view over the store" pattern
is realised: a host/path tree aggregated from `entries`, holding **no second
store**.

| Symbol | Cite | Contract |
|---|---|---|
| `Node` (+ `label`/`parent`/`children`/`origin`/`is_origin`) | `sitemap/mod.rs:430,446-466` | a path/host tree node with per-node param aggregation. |
| `NodeId(u32)` | `sitemap/mod.rs:105` | in-memory node handle (not persisted). |
| `Origin` (+ `new`/`of(&HistorySummary)`/`label`) | `sitemap/mod.rs:115,126,135,141` | `scheme://host:port` key; `of` derives it from a history row — the join key back to `storage.md § entries`. |
| `NodeStats`/`StatusSet`/`MimeSet` | `sitemap/mod.rs:350,271,311` | per-node rollups (status classes, mime kinds). |
| `ScopeView` (+ `of(&SharedScope,…)`/`in_scope`/`is_unconstrained`) | `sitemap/mod.rs:214,236,254,247` | overlays scope marks on the tree; reads the §scope engine. |

Derived from `storage.md § entries` via `HistoryQuery::path_prefix` /
`HistoryStore::query`. Covers **one** node kind (path) over one source slice —
not the general graph.

### 1b. Findings ↔ request provenance **EXISTING (partial edge)**
`findings/model.rs:201-235`: `Origin{kind,reference:String}`,
`OriginKind{History,Recast,Ritual,Oracle,ScanIssue,Service,Job}`. A free-text
pointer, finding→source. The real byte-level link is
`FindingsStore::add_evidence_from_history(finding, &HistoryStore, row, …)`
(`storage.md § findings store`, `findings/store.rs:862`) — this is **today's only
cross-store "finding → request" edge**, exactly the spec's named edge type, but
realised as evidence copy across two DBs rather than a typed graph edge.

### 1c. Scope engine **EXISTING**
`scope/mod.rs` — `Scope` with `is_in_scope`/`request_in_scope`/`host_in_scope`/
`connect_status`/`range_status` (`:289,380,399,424,473`), TOML/JSON persistence
(`storage.md § config`). Not graph nodes, but the gate every graph action and the
Apprentice cage (§5) must consult. Proxy applies it via `ScopeHooks`
(`scope/hooks.rs:47`).

### 1d. nmap/nxc ingestion into assets **EXISTING**
`AssetStore::import_job_output` (`storage.md § assets`, `assets/store.rs:601`) and
the gnmap/XML/SMB parsers (`assets/mod.rs:76 parse_gnmap`, `crate::tools::
parse_nmap_xml`, `parse_nxc_smb`) turn tool output into `hosts`/`services`/
`observations`/`discovered_urls`/`tls_results`/`smb_results` rows. These rows are
**the host/port/service/cred data the spec wants as nodes** — but they live in a
separate store (`hxas`), not as nodes over the transaction log.

### 1e. Service-action registry — one-direction orchestration **EXISTING**
`actions/registry.rs`: `ActionRegistry` `:188`, `actions_for(service,host,env)`
`:286`, `prepare`/`prepare_with` `:326,342`. Offers "Run ▸ tool" rows for an
*imported service* (S3/S4), gated by scope + human confirmation, results landing
in `jobs`/assets. This is the closest existing analogue to "orchestration from a
node" (§4) — but anchored on services only, not arbitrary node kinds, and it does
**not** pipe results back as graph nodes/edges.

### 1f. Insertion-point model **EXISTING**
`insertion/mod.rs:91 InsertionPoint`, `:247 InsertionPoints`, `from_selection`,
`insertion/discover.rs:69 discover`/`:75 discover_with`. Byte-range+encoding
points discovered per request (query/body/cookie/path). The spec counts an
insertion point as a node kind; today it is an **in-memory per-request** model
(shared with Ritual, reserved for Scanner), not a persisted node.

---

## 2. NEW-PER-SPEC — node / edge model (§4)

No graph/node module exists today (`grep` for a graph node type = none). The
following is the contract the spec implies, expressed as a **query layer over
`storage.md`**, not a second datastore.

### 2a. Nodes
A `Node` is a *derived* entity over the transaction store + its satellite rows.
Spec node kinds (§4): nmap host, open port/service, discovered endpoint (ffuf),
query/body **param name** and **param value** (distinct nodes), cookie, decoded
JWT, cred (from nxc), finding, insertion point, (implied) session.

Contract: `Node = (kind, key, derived_attrs, provenance → transaction rows)`.
Hosts/ports/creds derive from `storage.md § assets`; endpoints/params/cookies/
JWTs derive from `storage.md § entries`+`messages` (parsed via `http::` span/
param model and `transmuter` JWT decode); findings from `storage.md § findings`;
insertion points from §1f. **No node is a new source of truth** — each is a view
keyed back to stored rows.

### 2b. Edges
Spec names the edge substrate explicitly: the `parent_id` and `origin_ref`
columns on the transaction row (**NEW-PER-SPEC**, `storage.md § transaction-row
columns`), plus `session_id` for flow grouping. Typed edges include:
`finding → request` (today only §1b), `transaction → producer` (`origin_ref`),
`transaction → parent transaction` (`parent_id`, resend/mutation lineage),
`host → service`, `service → cred`, `request → insertion point`,
`param-value → param-name`. Contract: an edge is a column/foreign-key read, not a
stored adjacency list — "build the store well and the graph is a query layer."
**Blocked until** `parent_id`/`origin_ref`/`session_id` land in `entries`
(`storage.md § 1a`).

---

## 3. NEW-PER-SPEC — pivot ("anywhere → anywhere", §4)

Contract: stand on any node, one keypress → every sensible next action, computed
as `actions(node.kind) ∩ scope ∩ available-tools`. Generalises the existing
service-only `ActionRegistry::actions_for` (§1e) to all node kinds. For a
transaction node, pivots include lineage walks over `parent_id`
(`storage.md § 1a`), "open in Recast/Ritual", "add insertion point". Reads nodes
(§2a); fires via §4. Not built.

## 4. NEW-PER-SPEC — orchestration from a node (§4)

Contract: select a node → HEXE suggests/fires the right next tool (445 → nxc,
login form → ffuf/hydra) and **pipes results back into the graph**. Reuses:
`ActionRegistry` prepare/approve (§1e, scope-gated, human-confirmed), the `jobs`
runner, and — crucially — ingestion back as nodes. Today results land in `hxas`
via `AssetStore::import_job_output` (`storage.md § assets`); the NEW part is that
new findings/hosts/endpoints appear as graph nodes/edges automatically, not as
rows in a parallel DB. Depends on §2 node/edge model + single-store unification
(`storage.md § 0`).

## 5. NEW-PER-SPEC — reverse enrichment (§4)

Contract: at proxy-capture time, auto-annotate a transaction from everything else
known — "this host also has 445 open; this param appeared in your ffuf hits; this
cookie decodes as a JWT with `alg=none`." Hook point: `HistoryStore::insert` /
`HistoryRecorder` (`storage.md § 1b/1d`), the same insert path Canary uses. Reads
across node kinds (assets ports, ffuf endpoints, JWT decode via `transmuter`) and
writes annotations as edges/notes. The existing `newest_response_for_url`
(`storage.md § 1b`) is the only cross-row lookup of this shape today. Not built.

---

## 6. Dependency cross-reference (graph ↔ storage)

- **graph → `storage.md § entries`/`query`**: every view (§1a sitemap, §2 nodes)
  reads `HistoryStore::query`/`get`; no graph node is a new store.
- **graph → `storage.md § transaction-row columns` (NEW)**: §2b edges and §3
  pivot-lineage are defined over `parent_id`/`origin_ref`/`session_id` — the
  graph cannot be a view until they exist.
- **graph ← `storage.md § 1b insert` (reverse-enrichment, Canary)**: §5 annotates
  at the insert hook.
- **graph → `storage.md § findings store`**: §1b finding↔request edge is
  `add_evidence_from_history`.
- **graph → `storage.md § assets`**: §1d/§4 host/service/cred nodes and
  orchestration ingest derive from `AssetStore::import_job_output`.
- **graph → `storage.md § config` (scope)**: §1c/§3/§4 and the Apprentice cage
  consult `Scope`.
- **graph → `storage.md § 0` (single-store unification, NEW)**: §4 "pipe back
  into the graph" presumes nodes land in one store, not four DBs.
