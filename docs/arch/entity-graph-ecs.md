# Entity graph: ECS-style world (Phase 0 audit and design)

*Status: **approved 2026-11-27** (the user accepted all seven recommendations
of section 15). Written against local `main` @ `b8bfb5d1`. Phase 0 is done
(this document and the ingest benchmark of section 13); the phases of
section 10 build the rest, tracked as checklist phase EG.*

Paths are relative to the repository root. `core/` is short for
`crates/hexe-core/src/`, `tui/` for `crates/hexe-tui/src/`.

## 1. Summary

The audit found that the current entity graph is **not a stored model**. It
is a set of query functions that derive nodes and edges from the one SQLite
engagement database each time the TUI asks. No graph type is written to
disk. The spec marks this as a locked decision ("the graph is a view, not a
system", `docs/hexe-spec.md` §2 and D0.2).

The brief assumes a graph with its own types, storage and file format that
can be migrated. That assumption does not hold, so three parts of the brief
change shape:

| Brief | What the code says | Proposal |
|---|---|---|
| Move the graph's storage to ECS | There is no graph storage; SQLite rows are the truth | The world is an **in-memory index derived from the store**, owned by the engine. Store rows stay authoritative. |
| New on-disk format plus migration from the old one | There is no old graph format | Persist only what the store cannot hold (tags, notes, plugin components, plugin relations) in new tables of the same database. "Migration" is an additive schema step; a project without the tables opens with an empty overlay. |
| Every node kind becomes an entity | Requests are nodes today, 100k+ per project | Hosts, ports, endpoints, params, credentials and findings become entities. Requests, param values, JWTs, insertion points and sessions stay store-derived ("virtual nodes"). |

The seven decisions this raised were settled by the user on 2026-11-27, all
as recommended. They are listed in section 15.

## 2. Agents

> **Process note (2026-12-13):** the `qa-engineer`, `ux-engineer` and `qa-tester` agents named in this plan were retired by the harness change in `docs/design/decisions.md`. Read their rows as the checks each phase needs (fresh-eyes review where the diff is risky, UX review via the `hexe-tui-design` skill, a real-app run via `drive-the-tui`); one owner builds each item and checks it against `CLAUDE.md` "Definition of done".

`.claude/agents/` holds five definitions. None covers architecture audit or
design, so Phase 0's audit and this document were done in the main session
(with two read-only search agents for the reader and writer inventories).

| Agent | Purpose (from its description) | Phases |
|---|---|---|
| `implementation-engineer` | Implements one item end to end: code, unit tests, doc touch-ups | 0 (benchmark only), 1, 2, 3, 4, 5, 6: all code, one phase per invocation |
| `qa-engineer` | Owns test strategy and harness; reviews each implementation diff; approves or rejects | 1 to 6: one review pass per phase |
| `ux-engineer` | Look, feel, discoverability; UX specs and review of interactive surfaces | 5 (Graph view, pivot menu, Map card move to queries; tutorial checklist), 6 (plugin pivots in menus) |
| `qa-tester` | Runs the real app by keyboard and mouse, files issues | 2 (confirm no visible change), 4, 5, 6 |
| `playtester` | First-time-user experience report | none planned; optional after 5 |
| main session | Plans, delegates, verifies, reports | all; design and architecture docs, since no agent matches |

The repo's lean process (CLAUDE.md, Definition of done) applies per phase:
build, one parallel review pass, one fix round, real-app test where there is
a surface. Phases 1 and 3 have no interactive surface, so they skip
`ux-engineer` and `qa-tester`.

## 3. Current state

### 3.1 Types (`core/graph/`, 4,750 lines with tests)

| File | Lines | Holds |
|---|---|---|
| `node.rs` | 219 | `NodeKind` (12 variants), `NodeId` (enum carrying the key), `Node { id, label, detail }` |
| `edge.rs` | 174 | `EdgeKind` (20 variants), `Edge`, `EdgeGroup`, `Neighbors`, `Count::{Exact, AtLeast}` |
| `derive.rs` | 1,588 | `Graph<'a>`: borrows the stores; `node`, `neighbors`, `pivots`, `facets`, `roots`; `Caps`, `CredRef`, `Orchestration` |
| `pivot.rs` | 297 | `Pivot`, `PivotGroup`, `PivotAction` (closed enum the TUI interprets), `HistoryFilter` |
| `enrich.rs` | 130 | `Enrichment`, `Annotation`: reverse enrichment of one request |
| `card.rs` | 1,780 | `Card`, `Section`, `CardRow`: the Map lens's node card, one bounded call |
| `select.rs` | 65 | `node_for_selection`: editor selection to param/cookie/value node |

`NodeId` is exactly the central per-kind enum the brief wants to remove:

```rust
pub enum NodeId {
    Request(HistoryId), Host(String), Service { host, port }, Endpoint { origin, path },
    ParamName(String), ParamValue { name, value }, Cookie(String), Jwt(String),
    Cred(String), Finding(FindingId), InsertionPoint { request, taxonomy }, Session(String),
}
```

Adding a kind today means a new `NodeKind` and `NodeId` variant and a new arm
in about 15 `match` sites across both crates (section 3.4).

### 3.2 Storage and persistence

There is none for the graph. `Graph<'a>` holds `&HistoryStore`,
`Option<&FindingsStore>`, `Option<&AssetStore>`, `Option<SharedScope>`, a
`Vec<CredRef>` and an optional action catalogue. Every answer is one or more
bounded SQL queries. No graph type derives `Serialize`.

The data lives in:

| Data | Where | Format |
|---|---|---|
| Requests, responses, lineage (`parent_id`, `origin_ref`, `session_id`) | `history.sqlite`, tables `entries`, `messages`, `blobs`, FTS5 | SQLite, `application_id` `hxhi`, `PRAGMA user_version` |
| Hosts, addresses, names, services, discovered URLs, imports, jobs, TLS/SMB results | same file, asset tables | version in `subsystem_schema('assets', n)` |
| Findings, evidence | same file, findings tables | version in `subsystem_schema('findings', n)` |
| Scope rules | `<project>/scope.toml` | in-scope status is always computed, never stored |
| Credential references | `<project>/credentials.toml` + keychain | |
| Canary definitions | `<project>/canary.toml` | hits are in memory only (`CanaryEngine`) |

### 3.3 Writers (what feeds the graph)

No code writes "to the graph". These code paths write the rows it is derived
from. All run off the UI thread (`spawn_blocking` inside each store).

| Source | Call | Site |
|---|---|---|
| Proxy | `HistoryStore::insert`, batched (256 rows or 50 ms) | `core/history/recorder.rs:302` |
| Recast | `insert` | `core/recast/engine.rs:840` |
| Ritual | `insert`, batches of 256 | `core/ritual/record.rs:52` |
| Scanner | `insert` | `core/scanner/runner.rs:864` |
| Apprentice send | `insert` | `tui/engine/apprentice.rs:2022` |
| ffuf live recorder / replay | `insert` | `core/recorder.rs:242`, `core/actions/replay.rs:398` |
| Managed browser errors, example seed | `insert` | `tui/engine/browser.rs:473`, `tui/engine/example.rs:439` |
| nmap XML/gnmap, ffuf file import | `AssetStore::import_spec[_again]` | `tui/engine/assets.rs:136` |
| nmap job output | `import_job_output` | `core/jobs/manager.rs:1037` |
| nxc, sslscan, ffuf job results | `finish_job` → `results::link` | `core/jobs/manager.rs:757` |
| Findings (user, import, scan issue) | `FindingsStore::create/update/delete/…` | `tui/engine/findings.rs:140–304` |
| Canary hits | `InsertObserver` + initial sweep, in memory | `core/canary/mod.rs:488`, `tui/engine/canary.rs:56` |
| Credentials | `CredStore::add/update/delete` | `tui/engine/creds.rs:447–466` |

**Proxy ingest path.** Session → `EngineEvent::ProxyExchange` → fan-out task
→ `HistoryRecorder` (batching) → `HistoryStore::insert` (parse, one
`IMMEDIATE` transaction: `entries`, 1 to 2 `blobs`, `messages`, FTS) → after
commit and outside the lock, `InsertObserver::observe_insert` per row (today:
Canary's Aho-Corasick pass and the post-receive hooks) → `HistoryEvent::Added`.

**Change signals available today.** `HistoryStore::subscribe()`
(`Added`/`Updated`/`Deleted`/`Cleared`) and `FindingsStore::subscribe()`
exist. `AssetStore` has **no** event stream; the engine knows when an import
or job finishes.

**Tech fingerprinting does not exist.** Service product and version come
only from nmap. There is no `Server`/`X-Powered-By` reading. A `Tech` system
in Phase 4 is new behaviour, not a move.

### 3.4 Readers

Engine API: `EngineHandle::graph()` → `GraphApi` (`tui/engine/graph.rs`):
`available`, `focus(NodeId)`, `roots()`, `pivots(NodeId)`,
`enrich(HistoryId)`, `card(CardKey)`. Each returns a `RequestId` and answers
with one `EngineNotice::Graph { request, result: GraphReply }`.

| Reader | Site | Uses |
|---|---|---|
| Target › Graph view | `tui/tools/target/graph.rs:143–288` | `focus`, `roots`; matches every `NodeId` (`node_stub`) |
| Map lens node card | `tui/tools/target/api.rs:202`, `card.rs`, `card_ops.rs`, `card_render.rs` | `card`; matches `NodeId`, `SectionKind`, `PivotAction` |
| Pivot popup (context menu) | `tui/app.rs:2417–2420`, `5137–5170`, `menu.rs:1105–1149` | `pivots`; `ToolView::graph_node` |
| Pivot execution | `tui/app.rs:3005` (`run_pivot`), `3100` (`complete_pivot`) | every `PivotAction` variant |
| Proxy request detail | `tui/tools/proxy/mod.rs:657–673` | `enrich` |
| `ToolView::graph_node` | Proxy `:2451`, Logger `:1824`, Recast `:1572`, Findings `:3449`, Scanner `:1156`, Target `:4575` | build a `NodeId` from the selection |
| Space/Act menu | `tui/shell/app_quick.rs:326–430` | `graph_node`, `NodeKind` titles |
| Apprentice window | `tui/apprentice/app_window.rs:1137–1170` | `graph_node` as "about" context |
| Apprentice `get_entity` (MCP) | `tui/engine/apprentice.rs:1020`, `1313`, `2139–2190`; `core/apprentice/tools.rs:365–410`, `1386`, `1436` | builds a core `Graph` **directly**, not through `GraphApi`; flattens to its own JSON DTOs; `node_ref` strings are an MCP-visible contract |

Tests: 10 test files plus 5 in-file modules reference graph types; 5 Graph
view snapshots and 14 Map surface snapshots render graph output.

### 3.5 Where the current model already converges, and where it does not

- nmap XML, gnmap and ffuf imports converge on one `hosts` row
  (`find_host`: by key, then by any address) and one `services` row
  (`UNIQUE (host, proto, port)`).
- **Proxy traffic does not converge with scan data.** The graph keys a
  traffic host by its lowercased name string (`NodeId::Host("shop.example")`),
  the asset tables by `ip:<addr>` or `name:<validated name>`. The two are
  joined at query time by a name lookup, never as one entity. This is the
  duplicate the brief's requirement 2 is about.

  *Corrected 2026-11-27 (found while writing the EG5 spec).* An earlier
  version of this bullet said the join "misses hosts browsed by a name the
  scan did not validate". That was wrong on two counts. `validated` on a
  host name means it passed **strict hostname syntax**
  (`assets::validate::hostname`: letters, digits, hyphens, dots), not that
  the name was verified to belong to the host. And today's lookup
  (`Graph::host_services`) matches **any** recorded name of a host row,
  validated or not, from any source (user, scan, certificate, PTR). So
  today a PTR or certificate name already joins traffic to a scanned host,
  and so does a recorded name that fails the strict syntax (one with an
  underscore, say). Decision 6 as built merges on syntactically valid
  recorded names, which matches today for those, and would stop joining the
  syntactically odd ones. Section 15 carries the follow-up question.
- Param nodes are global by name (`ParamName("id")` is every `id` on every
  host). Endpoint nodes are `{origin, path}` with no method.

## 4. Where the brief and the code disagree

**4.1 A materialised world against D0.2.** The spec says, as a locked user
decision: no materialised graph table, the graph is a query layer. The brief
asks for an engine-owned world with entities, components and relations.
These can be reconciled, and the reconciliation is the core of this
proposal:

- The world lives **in memory**. It is built from the store when a project
  opens and kept current by change events. It can be thrown away and
  rebuilt at any time. The store rows remain the only source of truth for
  everything they hold today.
- Only data with no home in the store is persisted by the world: user tags
  and notes on entities, plugin components, plugin relations (section 9).

This keeps the spirit of D0.2 (nothing to keep in sync on disk, the store is
the truth) and amends its letter (the view is now cached in memory and
maintained incrementally). It is your decision to amend; see section 15,
item 1.

The alternative, if you do not want to amend D0.2: keep derivation on demand
and add only the component/provider registry on top of `Graph<'a>` (new
kinds of data and plugin pivots become registered query providers). That
delivers requirements 1 and 3, part of 2, and not 4: a query such as "all
in-scope endpoints with a finding" stays a multi-table SQL scan plus a scope
check per row.

**4.2 Requests as entities.** A project holds 100k+ transactions. Making
each one an entity means opening a project parses every stored request, and
every proxy exchange creates an entity with relations to each of its params.
That contradicts "ingest must not get slower" and buys nothing the store's
indexes do not already give. Proposal: transactions are not entities.
`ObservedIn` is answered by a store query (the existing `HistoryFilter`),
not by stored relations. The same holds for param values, JWTs, insertion
points and sessions. The facade keeps serving them from the store.

**4.3 "Existing project files still load, write a migration."** There is no
old graph format to migrate. The constraint is met by: (a) the world needing
nothing on disk to exist, and (b) the overlay tables being additive, with
their own row in `subsystem_schema`, so a file written before this work
opens unchanged. A fixture database produced by today's code is the
regression test.

**4.4 Phase 4 "move tech logic into systems".** There is no tech logic to
move (section 3.3). Phase 4 either adds a small passive `Tech` system
(response `Server` / `X-Powered-By` headers, nmap product/version) or drops
it. Adding it is user-visible. Recommendation: build it as the worked
example of section 11 but show it nowhere until Phase 5.

**4.5 Port and Service.** The asset tables have one row per
`(host, proto, port)` holding both the port and what runs on it. Two
entities joined by a relation would always come in pairs. Proposal: one
entity carrying a `Port` component (number, protocol, state) and, when
known, a `Service` component (name, product, version, tunnel). This is the
brief's own rule ("an entity's kind is the set of components it has")
applied.

## 5. Target design

### 5.1 Layout

```
core/graph/world/         new, Phase 1; no ratatui, no tokio, no SQLite
  entity.rs               EntityId, generational allocator
  storage.rs              SparseSet<T>, erased storage trait
  component.rs            Component trait, ComponentRegistry, DynComponent
  relation.rs             Relation, RelKind, RelationIndex
  key.rs                  EntityKey, KeyIndex, normalisation
  commands.rs             Commands buffer
  change.rs               GraphChange, ChangeLog, coalescing
  query.rs                typed queries, traversal
  pivot.rs                PivotProvider registry
  components/<name>.rs    one module per built-in component (+ its system)
tui/engine/world.rs       Phase 2; the one writer task, EngineHandle surface
```

`hexe-core` owns the types and the logic. The engine (in `hexe-tui`) owns
the instance, as it owns the stores today.

### 5.2 Entities

```rust
pub struct EntityId { index: u32, generation: u32 }
```

A free list reuses indices; `generation` increments on reuse, so a stale id
never resolves. **Entity ids are session-local and are never persisted or
sent to the Apprentice.** Durable identity is the natural key (5.5).

### 5.3 Components

```rust
pub trait Component: Send + Sync + 'static {
    const NAME: &'static str;                 // stable, namespaced: "host", "seen"
    /// Two writers set the same component: how they combine. Default: replace.
    fn merge(&mut self, newer: Self) where Self: Sized { *self = newer; }
}
```

One `SparseSet<T>` per type (dense `Vec<(u32, T)>` plus a sparse index), held
behind an erased trait in a `TypeId` map so the world can drop all of an
entity's components without knowing their types.

Built-in components:

| Component | Data | Set by |
|---|---|---|
| `Host` | addresses, names with source and validated flag | asset sync, traffic ingest |
| `Os` | name, accuracy, CPEs | asset sync |
| `Port` | number, protocol, state | asset sync, traffic ingest |
| `Service` | name, product, version, extra, tunnel | asset sync |
| `Endpoint` | method, normalised path | traffic ingest, discovered URLs |
| `Discovered` | status, length, words, source job/import | asset sync (ffuf) |
| `Param` | location, name | traffic ingest |
| `Credential` | label, kind, user name; never a secret | credentials sync |
| `Finding` | finding id, title, severity, status | findings sync |
| `Provenance` | set of `(source, first, last)`; `merge` = union | every writer |
| `Seen` | first, last, count; `merge` = widen and add | every writer |
| `InScope` | marker (plus `Excluded` marker) | scope system |
| `Tags`, `Note` | user data, **persisted** | user, plugins |
| `Tech` | name, version, evidence | tech system (new) |
| `CanaryHit` | canary id, hit count, last transaction | Canary system |

There is no `NodeKind`. Code that needs a title for an entity asks a small
ordered table of "has component X → title", registered with the component.

Dynamic components: `DynComponent { name, value: serde_json::Value }`, one
sparse set per name in a `HashMap<CompName, SparseSet<Value>>`. Names are
namespaced by plugin id (`plugin.<id>.<name>`); values are size-capped
(64 KiB) and depth-capped at the boundary.

### 5.4 Relations

```rust
pub struct Relation { pub from: EntityId, pub kind: RelKind, pub to: EntityId }
pub enum RelKind { Contains, FoundOn, AuthenticatesTo, Reflects, Plugin(RelName) }
```

`RelationIndex` keeps `out: HashMap<(EntityId, RelKind), SmallList<EntityId>>`
and the mirrored `inc`. `neighbors(id, kind, dir)` is one lookup. Removing an
entity walks both maps for it and removes the mirrored entries. Duplicate
relations are ignored.

`ObservedIn` is not a stored kind (4.2). It is a **virtual relation**: the
query layer answers it from the store with the entity's key turned into a
`HistoryFilter`, bounded by the existing `Caps`, reporting `Count::AtLeast`
past the cap as today.

Mapping from today's 20 `EdgeKind`s:

| Today | Becomes |
|---|---|
| `HasService` / `OnHost` | `Contains` host → port, read in either direction |
| endpoint under service, param under endpoint | `Contains` |
| `HasFinding` / `FindingOf` | `FoundOn` finding → host / port / endpoint / param |
| `HasCredential` / `AppliesToHost` | `AuthenticatesTo` credential → host / port |
| `RequestTo`, `AppearedIn`, `CarriesParam`, `CarriesCookie` | virtual `ObservedIn` |
| `ResendOf`, `ResentAs`, `ProducedBy`, `AlsoProduced`, `SameSession`, `HasValue`, `OfParam`, `DecodesAsJwt`, `HasInsertionPoint`, `OnRequest` | stay store-derived, between virtual nodes |
| (new) | `Reflects` param → endpoint, from Canary hits |

### 5.5 Identity, upsert and normalisation

```rust
pub enum EntityKey {
    Host(HostKey),                                   // Ip(IpAddr) | Name(String)
    Port { host: EntityId, proto: Proto, number: u16 },
    Endpoint { port: EntityId, method: Method, path: String },
    Param { endpoint: EntityId, location: ParamLocation, name: Box<[u8]> },
    Credential(String),                              // project credential id
    Finding(FindingId),
    Plugin { namespace: CompName, key: String },
}
world.upsert(key) -> EntityId   // through Commands; see 5.6
```

An entity can hold several keys (aliases). A host with two addresses and
three validated names has five keys that resolve to one entity.

Normalisation rules. Each reuses a function that already exists so that
graph identity, scope and the asset tables cannot disagree:

| Key part | Rule | Existing code reused |
|---|---|---|
| Host address | Parse as IP; IPv6 unbracketed and canonical; IPv4-mapped IPv6 folded to IPv4; zone ids dropped | `scope::NormHost::parse`, `scope::host::canonical_ip` |
| Host name | ASCII-lowercase; one trailing dot removed; must be a name `NormHost` accepts (letters, digits, `.`, `-`, `_`), so graph identity agrees with scope and internal names with `_` get an entity. A name that fails gets no host entity. The stricter `assets::validate::hostname` still decides whether a name may alias an address-keyed host. | `NormHost::parse`, `assets::validate::hostname` |
| Name ↔ address | A name is an alias of an address-keyed host **only when it is validated** for that host (user, scan, certificate, PTR: the `host_names.validated` flag). An unvalidated or unknown name is its own name-keyed host. | policy of decision L3/L5 in CLAUDE.md |
| Port | Protocol from the source; traffic is always `tcp`. Number from the target, never from the `Host` header. | `net::Target` |
| Scheme | **Not part of any key.** http and https on one port are one port entity; the tunnel is `Service` data. | |
| Method | Bytes as sent if a valid token of at most 16 bytes, else the bucket `OTHER`. Not case-folded (methods are case-sensitive). | |
| Path | Query and fragment dropped; `\` → `/`; `%XX` of unreserved characters decoded, other hex upper-cased; `//` collapsed; `.` and `..` resolved; trailing slash kept; case kept; matrix parameters kept. Non-UTF-8 paths keyed by their `\xNN` escaped display form, not dot-resolved. Paths over 4,096 bytes, and paths whose normal form changes when normalised again (`normalize_path` is single-pass, e.g. `%%361`), get no endpoint, so a key always reads back as itself. | `scope::rule::normalize_path` |
| Param location | `query`, `form`, `json`, `multipart`, `xml`, `cookie`: the first two segments of the insertion taxonomy | `insertion::Context::taxonomy` |
| Param name | Exact bytes, case-sensitive, percent-decoded once for `query` and `form`; JSON params keyed by their JSON path with array indices replaced by `[]` | `insertion::discover` |
| Cookie | A `Param` with location `cookie` under the **port** entity's root endpoint `(*, "/")`, since cookies are not per path | |

**Merging.** When a later import validates a name for an address-keyed host
while a name-keyed host for that name already exists, the two entities are
merged: components combine through `Component::merge`, relations are
re-pointed, keys are re-pointed, and a `GraphChange::EntityMerged { from,
into }` is emitted. This is an addition to the brief's change list; without
it the acceptance check "nmap then proxy yields one host" holds only when
the scan comes first.

**Caps.** At most 5,000 endpoints per port and 64 params per endpoint (the
existing `PARAMS_PER_REQUEST`). Past a cap the entity is not created, the
parent gets a `Truncated` marker, and counts read `N+`. No path templating
(`/user/123` and `/user/124` are two endpoints) in this work; see risks.

### 5.6 Commands and changes

Systems never touch storage. They push to a `Commands` buffer:
`upsert(key)`, `set::<C>(target, value)`, `remove::<C>(target)`,
`relate(from, kind, to)`, `unrelate(..)`, `despawn(target)`, where a target
is an `EntityId` or a key issued earlier in the same buffer.

`world.apply(commands) -> ChangeLog` runs commands **in push order** and is
the only mutation entry point. Each applied command that changed something
appends one `GraphChange`:

```rust
pub enum GraphChange {
    EntityAdded(EntityId), EntityRemoved(EntityId), EntityMerged { from, into },
    ComponentSet { entity, component: CompName }, ComponentRemoved { entity, component },
    RelationAdded(Relation), RelationRemoved(Relation),
}
```

A `set` whose merged value equals the stored one emits nothing, so repeated
ingest of the same exchange is silent apart from `Seen`.

**Coalescing.** Within one applied batch: several sets of one component on
one entity fold to one `ComponentSet`; add then remove of the same entity
folds to nothing. Subscribed systems receive the batch's coalesced list
after apply; commands they issue form the next batch. A cascade is cut after
8 rounds with a logged warning, and the remainder runs on the next tick.

**To the TUI.** No per-entity change list crosses to the UI. The engine
sends one coalescing `EngineNotice::GraphChanged { version, touched:
ComponentMask }` (latest wins, like `EngineNotice::Apprentice`). A view that
is showing graph data re-asks its query when the version moved and the mask
intersects what it shows.

### 5.7 Ownership and concurrency

- One `World` per open project, inside the engine, behind
  `Arc<RwLock<World>>` (the same shape as `CanaryEngine`'s state).
- **One writer:** the world task. It alone takes the write lock, only inside
  `apply`, never across an `.await`.
- Readers are `GraphApi` tasks off the UI thread. A reader takes the read
  lock, runs a bounded in-memory query, copies the result out and releases
  the lock before any store query or `.await`. The UI thread never takes the
  lock; it receives `GraphReply` values as today.
- The world task's inbox is a bounded channel. Producers use `try_send`.

### 5.8 Ingest without slowing the proxy

The world rides the existing `InsertObserver` slot (it already fans out to
Canary and the hooks):

1. On the insert task, after commit: copy the target, the request head and
   at most 64 KiB of body, and the response head (at most 8 KiB), then
   `try_send` to the world task. No parsing here.
2. If the inbox is full, nothing blocks and nothing is dropped silently: the
   observer records the lowest unprocessed history id, and the world task
   later catches up with `HistoryStore::for_each_message` from that id.
3. The world task parses (params through `insertion::discover`), builds
   `Commands`, applies them.

Cost added to the insert path: one bounded copy and one channel send per
row. The benchmark in section 13 measures exactly this path.

### 5.9 Building the world when a project opens

A background task, in this order: hosts, ports and discovered URLs from the
asset tables; findings; credentials; scope marking; then endpoints and
params by streaming history newest-first in chunks. The world carries a
watermark ("history covered from id A to id B").

Until the watermark covers the store, graph answers that need traffic
entities come from the **existing store derivation**, which stays in the
tree until Phase 5. This is what makes Phase 2 free of behaviour change.

Phase 3 measured the rebuild on a 100k-row project at 2.0 s in the
background (section 5.14), so the cache-table fallback considered here is
not needed.

### 5.10 Systems

A system is a function `fn(&World, &ChangeLog, &mut Commands)` plus a
declaration of the component names it subscribes to.

| System | Trigger | Does |
|---|---|---|
| Traffic ingest | observer message | upsert host, port, endpoint, params; set `Seen`, `Provenance` |
| Asset sync | import finished, job finished (engine hooks; `AssetStore` has no event stream) | re-read changed hosts and services; upsert; set `Host`, `Os`, `Port`, `Service`, `Discovered` |
| Findings sync | `FindingsEvent` | upsert finding; `FoundOn` to the entities named by its assets, origin row and evidence rows (the existing `FindingsStore::owners` logic) |
| Credentials sync | credential snapshot change | upsert credential; `AuthenticatesTo` |
| Scope marking | `ComponentSet` of `Host`/`Endpoint`, and scope rule change | set or remove `InScope`/`Excluded` via `Scope::host_status` / `url_status`; a rule change re-marks everything in chunks |
| Canary tracking | `CanaryEngine` hit | resolve the hit's transaction to its endpoint; set `CanaryHit`; `Reflects` |
| Tech (new) | traffic ingest message, `ComponentSet` of `Service` | set `Tech` |
| History deletes | `HistoryEvent::Deleted/Cleared` | marks the world's traffic part stale; a rebuild of counts is scheduled (entities derived only from deleted rows disappear on rebuild) |

### 5.11 Queries and pivots

```rust
world.query::<(Endpoint, InScope)>()        // iterates the smaller set, probes the other
     .filter(|e| world.has_incoming(e.id, RelKind::FoundOn))
world.neighbors(id, RelKind::Contains, Dir::Out)
world.ancestors(id, RelKind::Contains)      // param → endpoint → port → host
world.path(from, to, max_depth)             // bounded breadth-first, depth ≤ 6, ≤ 10k visits
```

"All in-scope endpoints with a finding" is the first line above: a walk of
the smaller of two sparse sets with an O(1) probe per entity, no SQL.

Pivots:

```rust
pub trait PivotProvider: Send + Sync {
    fn requires(&self) -> &[CompName];                    // "entities with component X…"
    fn pivots(&self, cx: &PivotCx<'_>, id: EntityId) -> Vec<Pivot>;   // "…offer action Y"
}
```

The built-in pivots in `derive.rs:1107–1575` become providers registered
with their component module. `PivotAction` stays a closed enum the TUI
interprets, with one added variant for plugins,
`Plugin { plugin, item, entity_key }`, routed like today's
`Action::PluginMenuItem` to a `PluginEffect`. Scope gating of Orchestrate
pivots and the "never auto-sends" rule (rule 9) are unchanged.

### 5.12 As built in EG1 (2026-11-27)

Points where the code settled something this section left open:

- `Component` also requires `Clone + PartialEq` (an unchanged `set` must be
  detectable).
- A key that embeds a parent `EntityId` is session-local. The persisted
  text form is a separate `DurableKey` that spells each parent by its own
  key, e.g. `param:ip:10.0.0.5/tcp/443/GET /admin/?query:id`. Golden tests
  pin the text of every key kind; a property test checks the byte-exact
  round trip.
- An entity has one key kind (host, port, endpoint, …), read from its keys;
  a parent, alias or merge of the wrong kind is rejected. This is identity,
  not data: what an entity *carries* is still its component set.
- Upserting a child key also adds the `Contains` relation. Despawning a
  parent despawns the children left without a key.
- `add_alias` onto a key another entity holds is rejected (`KeyTaken`);
  merging is always an explicit command. Aliases obey the child caps. A
  merge never drops data, so it may leave the survivor above a cap.
- In a merge the merged-away entity's component value is passed to `merge`
  as the newer one. **EG2 must give `Port` and `Service` a field-keeping
  `merge`**, or traffic data would replace scan data such as port state.
- Coalescing keeps the last event per component or relation, follows merge
  chains to the final survivor, and drops events on entities removed in the
  batch. A property test compares the world before and after every batch:
  no net change goes unreported (extra events are possible, hidden ones
  are not).
- Dynamic component names must start with `plugin.`; anything else is
  refused, so a plugin cannot take a built-in name.
- A literal method `OTHER` shares the bucket key, and `*` is the cookie
  root's method.
- `path()` answers `Found`, `NotFound` or `Truncated` (a cap was hit).
- A pivot provider that panics is disabled. Its row count is not capped
  yet; EG6 adds that with the plugin budgets.
- Measured (release, 100k synthetic exchanges, loaded machine): about 1.0 µs
  to upsert an exchange's host, port, endpoint and three params and set
  `Seen`; 20 to 170 ns per neighbour lookup; 30 to 70 ns per entity for a
  two-component query with a relation probe.

### 5.13 As built in EG2 (2026-11-27)

- **Modules.** `core/graph/feed.rs` (pure functions: store rows in,
  `Commands` out), `core/graph/observe.rs` (the insert observer and its
  queue), `core/graph/shared.rs` (`SharedWorld`: the lock, the coverage
  record), `core/graph/facade.rs`, `tui/engine/world.rs` (the one writer
  task).
- **Coverage is proven, not assumed.** `AssetStore` and `FindingsStore`
  carry a change counter (`generation()`), bumped inside every write that
  can change what the graph reads, by a drop guard so a cancelled caller
  cannot skip it. The world records the generation it mirrored after
  checking its mirror against the rows it read. The facade serves a group
  from the world only when the store's counter equals the recorded one at
  that moment; otherwise the store code runs, unchanged.
- **What the facade serves from the world:** host → services, host →
  findings, host ↔ credentials. Left on the store path because identity
  could not be proven cheaply: finding → request/host, every `RequestTo`
  group, the card's direct asset reads. To reproduce the store's order the
  world keeps each asset row verbatim with its position (`AssetHost`,
  `AssetService` mirror components); EG5 drops them with the facade.
- **Observer queue.** A mutex-and-swap queue with pooled buffers, not a
  tokio channel (a channel cost 10 to 14 % on the observer case). 2,048
  rows or 16 MiB; past either the row is refused, the lowest refused id is
  recorded, and the task re-reads the store from it. The consumer lingers
  2 ms after a burst so the insert path pays for one wake-up per burst.
- **At most once.** The task keeps the history ids it has folded in as
  ranges; the live path, the catch-up and the newest-first opening pass all
  check them. One page of the opening pass runs per live burst, so steady
  traffic cannot starve it.
- **Asset sync** re-reads the asset tables on a (coarse) `AssetsEvent`,
  debounced 200 ms after the last event and at most 1.5 s after the first,
  planned and applied in a blocking job in chunks of 4,000 commands; the
  asset part is uncovered from the first chunk until the mirror check
  passes. Asset rows that disappear, and any history delete or clear,
  rebuild the world from scratch.
- **Known limits, carried forward.** A live row's `Seen` time is when the
  task took it, a re-read row's is its start time (EG4: pass the start time
  through the observer). Two asset rows that share their only key (an
  ffuf-created name-only host and a scanned host with that validated name)
  are one identity in the world, so the asset part never reports covered
  for that project and the facade stays on the store. Discovered URLs are
  keyed under `GET`. Traffic-derived endpoints are capped per port
  (5,000) but not per project.
- **Ingest benchmark** (design 13), same binary with and without the graph
  observer, 5 runs each, back to back. The quiet pair (run spread 0.6 to
  2 %):

  | Case | Without | With | Change |
  |---|---|---|---|
  | `single` median | 281.6 µs | 256.8 µs | −8.8 % (noise; spread 12 to 14 %) |
  | `batch256` median | 133.1 µs | 133.5 µs | +0.3 % |
  | `observer` median | 7.22 µs | 7.66 µs | +6.1 % (+0.44 µs per row) |

  Inserting an exchange is unchanged within measurement noise. The
  observer-only case, which isolates the added copy, is 0.44 µs slower per
  row: above the 5 % line for that one case, and about 0.3 % of an insert.
  A second pair taken under load read +4.3 %, +14.3 % and +9.1 % with run
  spreads of 14 to 44 %, which is noise, not signal.

### 5.14 As built in EG3 (2026-11-27)

Section 9 is implemented as written; the rules it left open:

- **Modules.** `core/graph/overlay/store.rs` (`GraphOverlayStore`, its own
  connection on the engagement database), `overlay/track.rs` (`Tracker`:
  pure bookkeeping from a `ChangeLog` to row writes), `core/graph/world/
  persist.rs` (`Persistent`: a component opts in with a `VERSION`, serde
  and a `normalise` that cuts a value to its caps on save),
  `tui/engine/world_overlay.rs` (the writer).
- **Set and merge are different things.** `set` replaces a `Note` or
  `Tags` value; `Component::absorb` (default: `merge`) is what an entity
  merge and a stored-row load use, where notes are joined and tags united.
  Accumulating components (`Seen`, `Provenance`) keep `merge` for both.
- **Unknown and frozen rows.** A row whose component nothing claims, a row
  of a known type with a newer `version`, invalid JSON or a value too
  large to read (256 KiB) is never read into the world, never rewritten,
  never deleted; a write that would land on it is skipped. *(EG5b fix,
  QA-EG5b-1/2:)* a valid row of the current version whose value is only
  over the component's caps (more than 256 tags, a note over 16 KiB) is
  **not** frozen: it is cut when loaded, exactly as `normalise` cuts it on
  save, and the next write saves the cut value. Because a skipped write
  would leave a user's edit in memory only, the tracker lists the frozen
  rows of `tags` and `note` with why (`Tracker::kept`, in the coverage as
  `OverlayLoad::kept_rows`), and an edit that would land on one is refused
  before anything changes: `Can't edit the tags · saved by a newer HEXE ·
  not changed` (or `saved data unreadable`). The card and the Graph view
  say why on the row, the menu's `Edit` row is disabled with it, the
  dialog does not open. A frozen row found only by a read-first write
  (partial knowledge) joins that list and the views re-ask, so they show
  the change is not saved.
- **A removed entity is not a removed value.** Rows of an entity that goes
  away (a sync, a rebuild) return to a pending set (200,000 rows; past it
  a row is forgotten in memory only) and attach again when the key
  reappears. Only an explicit `remove` deletes a row.
- **Merge on disk.** Typed rows are combined and written under the
  survivor's primary key in one transaction. For a dynamic value the
  survivor's wins; the other row is kept as a shadow under what is now an
  alias key and deleted only by an explicit `remove`.
- **Partial knowledge.** A load reads at most 100,000 component rows,
  100,000 relation rows, 256 KiB per value and 64 MiB in all. If it was
  cut short, or a pending row was forgotten, every component write reads
  the stored row first and treats an unread one as loaded; a fully loaded
  session pays no extra read.
- **Write failures.** A failed batch becomes a backlog, one operation per
  row, written ahead of the next batch, every 30 s while degraded and at
  shutdown; the coverage record carries the error until a write succeeds.
  The final flush runs beside the other shutdown steps with its own bound
  (two busy timeouts plus a second: 11 s), only when something is queued.
- **Compatibility, verified.** A file without the tables opens and gets
  them; nothing else in it changes (other tables and `user_version`
  compared before and after). A `graph` version newer than the build makes
  the overlay unavailable with a reason while the project still opens. An
  **older binary ignores** the new tables and schema row: each store reads
  only its own `subsystem_schema` row (`assets/store.rs`, `findings/
  store.rs`) and history checks only `application_id` and `user_version`.
- **Rebuild time (section 5.9), measured in release mode** on 100,000
  history rows, 2,000 hosts with 10 services each, 500 findings and 1,000
  overlay rows (339 MiB on disk): engine start returns after 8 ms; the
  overlay is loaded at 11 ms, assets at 136 ms, findings and credentials at
  179 ms, **history at 2.0 s**; 48,750 entities; about 119 MiB more
  resident memory. **No cache table is needed**; the fallback of section
  5.9 is dropped.
- **Carried to EG4.** The change log of the second apply that attaches
  stored rows is not handed to callers yet; systems will need it. A
  dynamic row of an unloaded plugin that a merge re-keys is re-serialised
  (a very large number could lose precision).

### 5.15 As built in EG4 (2026-11-27)

- **Registry and scheduler** (`core/graph/world/systems.rs`). A component
  module registers its component, its change-driven systems (with what
  they subscribe to), its ingest systems (one recorded exchange in) and
  its pivot providers. After every apply the world task hands the
  coalesced change log to the subscribed systems in registration order,
  applies their commands as the next batch and repeats, at most 8 rounds;
  what is left is joined with newer changes on the next tick, so nothing
  is lost or run twice. A system that panics is contained and its commands
  for that round dropped. Chunked writes pause briefly between chunks so
  readers are not starved, and run in a blocking job. Traffic ingest is
  itself a registered ingest system. Two systems that answer each other
  forever would keep running at 8 rounds per tick; no built-in pair can,
  and EG6 disables a plugin system after repeated cuts.
- **One module, one line: proven.** Each built-in component lives in
  `core/graph/world/components/<name>.rs` with its systems and a
  `register` function; `components/mod.rs` lists them once in
  `builtin_components! { … }`, which is also where the persistence
  registry comes from. Adding `Tech` changed exactly one token outside
  `tech.rs`: `, tech` in that list. (Its response-head input was one-time
  plumbing that any later response-reading component reuses.)
- **Scope marking.** `InScope` / `Excluded` on hosts (`Scope::host_status`
  over every key of the host: excluded wins, else any in scope) and on
  endpoints (`Scope::url_status`). An endpoint's scheme is in no key, so
  it is inferred (a TLS tunnel from a scan or port 443: https; port 80:
  http); where it is unknown both are tried and **the stricter answer
  wins**: excluded if either is, in scope only if both are. A property
  test checks every `InScope` endpoint against `url_status` under every
  possible scheme, and that a re-mark equals a fresh mark. A rule change
  (through `EngineHandle::set_scope`, which wakes the world task) re-marks
  everything in chunks. **Nothing that sends, scans, runs a tool or cages
  the Apprentice reads these markers**; those paths still call
  `hexe_core::scope` (checked by search in review).
- **Finding linking.** `FoundOn` is added when a named host, port or
  endpoint appears after the finding and removed when the finding's
  targets change. In practice a safety net: the findings sync still
  creates the entities a finding names.
- **Canary tracking.** `CanaryEngine` signals only when a hit is recorded
  or the active set changes (nothing per inserted row). The world task
  reads hits since a cursor, resolves each transaction to its endpoint
  (one parse per row), sets `CanaryHit` on the endpoint and on the param
  that carried the token, and `Reflects` from that param to the endpoint
  whose response showed it. A failed history read is retried with backoff.
  Deactivating or removing a canary clears its data. The Canary tab's own
  data is untouched.
- **Tech** (new, shown nowhere yet). From the `Server` and `X-Powered-By`
  response headers (at most 8 items per port, 128 bytes each, control
  characters stripped) and from nmap's product and version when a
  `Service` is set, on the port entity. It only grows between rebuilds.
- **Carried forward and fixed.** A row's start time now travels through
  the observer (a defaulted `InsertObserver::observe_insert_at`), so a
  live row's `Seen` time equals a re-read one's. A world-wide cap of
  200,000 endpoints (discovered URLs included). A rebuild reads only the
  start of a large stored message through SQLite's incremental blob API
  (`rusqlite`'s `blob` feature; no new crate).
- **Measured.** Rebuild of the 100k-row project: history covered at 2.4 to
  2.6 s (2.0 s in EG3; engine start still 8 ms). The query "all in-scope
  endpoints with a finding" over 100,000 endpoints: 18.7 ns per entity,
  under 2 ms in all. Ingest, same binary with and without the graph, two
  back-to-back pairs: `batch256` −0.2 % and +2.9 %; `observer` +5.0 % in
  both (+0.36 µs per row); `single` +3.8 % and +22 % (the latter with a
  19 % run spread: load).
- **Known limits.** A scope exclude limited to one scheme can leave an
  unknown-scheme endpoint unmarked (stricter, never looser). Which
  endpoints survive past the world-wide cap depends on arrival order.
  Overlay rows read late do not pass through the systems (they carry only
  saved components, which no built-in system reads).

### 5.16 As built in EG5 (2026-11-27)

The user approved the six proposals of `docs/ux/entity-graph.md` as
recommended (section 15). Built in parallel lanes and merged (the merge
commits on `worktree-entity-graph-ecs` name each lane and what it decided).

- **The world is the only graph.** `core/graph/view/` is the read API:
  `EntityRef` (a world entity by its durable key, or a store-derived
  virtual node: request, param value, JWT, insertion point, session) with
  text forms that keep every old `node_ref` valid and add
  `endpoint:GET <origin><path>` and `entity:<key>`; `WorldGraph` answers
  resolve, roots, focus (with the card facts), neighbours, pivots, card,
  enrichment, selection and the Apprentice digest. The old derivation for
  hosts, ports, endpoints, params, credentials and findings and the EG2
  facade are deleted; a module-private store half remains for virtual
  nodes and for entities the world does not hold yet (while the build
  runs). The old pivots are frozen in `graph/view/pivots_golden.txt`.
- **Pivots are providers** registered by their component modules; every
  reader asks the world task's live registry, so plugin pivots appear.
- **One tool hook:** `ToolView::graph_node() -> Option<EntityRef>` (a Map
  method row gives its method endpoint; a Proxy or Recast param selection
  gives that request's param entity).
- **Live refresh (P6):** `EngineNotice::GraphChanged { version, touched,
  building }`, at most one every 250 ms with the last change always sent;
  `tools::live` (gate, holds, merge by stable key, sorted placement,
  `N new` badge, `↻ reading history` after 400 ms) used by the Graph view
  and the Map card. Holds: wheel, mouse button down, menu, dialog, text
  entry (palette and prompts included), selection.
- **Map tree (P2):** a path or folder with its own requests under two or
  more methods expands into one row per method, in one order everywhere
  (GET, HEAD, POST, PUT, PATCH, DELETE, OPTIONS, then the rest by bytes);
  filter chips hide a method row when all its rows match. Show in Traffic
  from a method row filters by that method, case kept (`method:=get`).
- **Card and Graph view (P1, P3, P4, P5):** `Joined` names the joining
  name and its source (`claimed` for PTR and certificate names); Sources
  are the real tools; params per endpoint and location with
  `+N elsewhere`; Tech, Canary (label and id), Scope with its rule, Seen,
  tags and a note (display only; editing is EG5b). Untrusted text uses the
  project escape model (`\xNN`, visible bidi and zero-width escapes),
  capped. A narrow title drops its meta first and the method last.
- **Apprentice:** `get_entity` reads the world; new fields (tech, scope
  reason, first and last seen, sources, canary counts, tags folded), every
  text field escaped and capped; the note never appears; the Tier 3
  observer view gets no tags.
- **Tutorial:** Map chapter gains a Facts look step (`region:card facts`)
  and a method press step on `/api/v1/users/42` (`row:<path>`, a named
  region per tree row); the facts have their own one-card first-visit
  tour; the headless test plays both by key and mouse.
- **Decision 6 as amended:** a recorded name that scope's `NormHost`
  accepts joins its host, whatever its source.

### 5.17 As built in EG6 (2026-11-27)

- **Surfaces** on the existing `Registration` boundary (`ApiVersion` 1.1):
  `Registrar::graph_component::<T>(name, title)` (stored as JSON under
  `plugin.<id>.<name>`), `graph_relation`, `graph_system`,
  `graph_pivot_provider`. Plugins name entities by key text, never by
  `EntityId`. Rhai: `fn graph()` declares names and subscriptions;
  `on_graph_change`, `graph_pivots`, `graph_invoke` and
  `graph_get/has/keys/neighbors/set/remove/relate/unrelate`.
- **Containment.** Writes only in the plugin's own namespace, on entities
  that exist, at most 1,024 operations and 1 MiB per batch (refused
  whole), values within the dynamic-component caps. Plugin systems run on
  their own task, each run on its own thread, at most 16 out at once; a
  run still out after 60 s disables its plugin. Native run budget 250 ms;
  Rhai keeps its operation and time budget. Strikes: a panic, an
  over-budget run, a batch with a refused write, three cascade cuts within
  ten minutes, a pivot provider over 250 ms; three strikes disable the
  plugin through the existing fault path. A cut carried from built-in
  work is not charged to a plugin. Labels and titles lose bidi and
  zero-width characters and are escaped when shown.
- **Pivots** reach the menu through `PivotAction::Plugin`, routed to the
  same effect path as plugin context-menu items (toast, clipboard,
  Transmuter, finding toast): nothing sends.
- **Persistence:** plugin components and relations are EG3 overlay rows;
  they survive unload and reopen untouched.
- **Example outside `hexe-core`:** `crates/hexe-tui/tests/graph_plugin.rs`
  (native) and `docs/examples/plugins/graph-risk.rhai` (Rhai) each add a
  component, a system and a pivot; the commit that adds them touches no
  `crates/hexe-core` path. Author guide: `docs/EXTENSIONS.md`, "Graph".
- **Ingest benchmark at the end of EG5/EG6** (2026-11-27, `b98c160e`,
  same binary with and without the graph observer, 5 runs each, two
  back-to-back pairs, load average 1.5 to 4.5): `batch256` +2.5 % and
  −0.3 %; `single` +5.0 % and −10.4 % (run spreads up to 12 %: noise);
  `observer` +6.7 % and +5.9 %, about 0.4 µs per row, the same cost EG2
  and EG4 measured. Against the Phase 0 baseline of section 13 (309 µs,
  156 µs, 7.4 µs) the graph-on medians now read 254 to 271 µs, 131 µs and
  7.4 µs: no case is slower, though Phase 0 ran on a busier machine.

## 6. Plugin surface (Phase 6)

All on the existing `Registration`-handle boundary (rule 8), `ApiVersion`
minor bump (additive).

| Surface | Native | Rhai |
|---|---|---|
| Component | `Registrar::component::<C>()` (typed) | `graph_set(key, "name", value)` / `graph_get` on `DynComponent`s in the plugin's namespace |
| Relation kind | `Registrar::relation("name")` | `graph_relate(from_key, "name", to_key)` |
| System | `Registrar::system(Arc<dyn GraphSystem>)` | `fn on_graph_change(changes)` returning commands as data |
| Pivot | `Registrar::pivot_provider(..)` | `fn graph_pivots(entity)` returning item maps |

Rules:

- Plugins address entities by key, never by `EntityId`.
- Plugin systems run on a **separate task** from the world task, fed by a
  bounded queue of coalesced changes. They read under a short read lock and
  return `Commands`. A slow plugin delays only its own queue; when the queue
  overflows the plugin gets one `Resync` change instead of the backlog.
- Budget per run: Rhai uses the existing operation and time `Budget`, which
  interrupts. A native system cannot be interrupted, so it is timed; a run
  over budget or a panic (contained by `crate::contain`) is a strike. Three
  strikes disable the plugin through the existing `PluginFault` path.
- A plugin's commands are validated on apply: its own namespace only for
  components and relation kinds, caps on count and size per batch.
- Unloading a plugin drops its registrations. Its stored components stay in
  the overlay (section 9) and are simply not interpreted.

The example plugin for the acceptance check lives **outside `hexe-core`**:
a Rhai script under `docs/examples/plugins/` and a native one compiled as an
integration test in `crates/hexe-tui/tests/`, both using only the public
boundary.

## 7. Storage backend decision

| Criterion | Custom (generational index + sparse sets) | `hecs` | `bevy_ecs` standalone |
|---|---|---|---|
| Serialisation and migration | Ours to write, but only for overlay components keyed by natural key (section 9); small | Optional serde helpers serialise whole worlds by entity; we need key-addressed rows and unknown-row preservation, so we would bypass them | Reflection/scene based, built for game scenes; not key-addressed |
| Relations | Own edge index (needed in every option) | None | One-to-many relationships as components; not a typed many-to-many edge set with reverse lookup by kind |
| Dynamic components | A map of sparse sets by name; trivial | Possible only through type-erased archetype APIs; awkward for runtime-named JSON values | Possible through runtime component ids and raw pointers (`unsafe`) |
| Change detection | Emitted at the one `apply` point, exactly the `GraphChange` we need | None | Per-component change ticks, pull-based; we need an ordered push log |
| Compile time | Negligible | Small | Large |
| Dependency weight | None (no `slotmap` either: the allocator is about 100 lines) | One crate plus small deps | Dozens of crates; MSRV must be checked against our 1.88 |
| What it gives us | Exactly what is used | Archetype iteration speed we do not need (queries here are set intersections over at most ~100k entities) | Scheduler, parallel systems, world we would mostly not use |

**Recommendation: custom storage, no new dependency.** The audit confirms
the brief's expectation. The three hard parts (key-addressed persistence,
typed relations with reverse adjacency, runtime-named components) are
outside what either library provides, and the repo has a consistent record
of hand-rolling small, testable cores over taking a dependency whose model
fights the need (highlighter, diff, frame codec, MCP server).

Not verified by building: the current MSRV of `hecs` and `bevy_ecs`, and
the exact shape of `bevy_ecs`'s relationship API in its newest release. The
recommendation does not depend on either.

## 8. Facade (Phase 2)

`Graph<'a>` keeps its public API (`node`, `neighbors`, `pivots`, `facets`,
`roots`, `enrich`, `card`) and its types. Internally:

- `NodeId::{Host, Service, Endpoint, Cred, Finding}` resolve through the
  `KeyIndex`; their structural neighbours (`HasService`, `OnHost`,
  `HasFinding`, `FindingOf`, `HasCredential`, `AppliesToHost`) come from the
  relation index.
- Everything else, and everything while the watermark is incomplete, runs
  the existing store code unchanged.
- `NodeId::ParamName(name)` maps to the set of `Param` entities with that
  name, so today's global "appeared in" answer is preserved.

Proof of no behaviour change: the 5 Graph view snapshots, 14 Map surface
snapshots and `graph/tests.rs` / `card_tests.rs` pass unmodified, and a new
differential test runs both paths over the same fixture store and compares
`Neighbors`, pivots and cards for every node.

Sample order and `Count` capping are part of the observable output, so the
world's relation lists must reproduce the SQL order (insertion order of the
underlying rows). This is the main risk of Phase 2.

## 9. Persistence (Phase 3)

**What is persisted:** components flagged persistent (`Tags`, `Note`), all
`DynComponent`s, and plugin relations. Nothing else; the rest is rebuilt.

**Where:** two tables in the one engagement database (`history.sqlite`,
decision F5), versioned by a new `subsystem_schema('graph', 1)` row. History
keeps `PRAGMA user_version`, which this does not touch.

```sql
CREATE TABLE graph_components (
  entity_key TEXT NOT NULL,      -- canonical key text, e.g. host:ip:10.0.0.5
  component  TEXT NOT NULL,      -- "tags", "plugin.acme.risk"
  version    INTEGER NOT NULL,   -- the component's own schema version
  value      TEXT NOT NULL,      -- JSON
  PRIMARY KEY (entity_key, component)) WITHOUT ROWID;
CREATE TABLE graph_relations (
  from_key TEXT NOT NULL, kind TEXT NOT NULL, to_key TEXT NOT NULL,
  PRIMARY KEY (from_key, kind, to_key)) WITHOUT ROWID;
```

- **Unknown components are preserved by construction.** Saving is a row
  upsert for the component that changed, never a rewrite of the whole set.
  A row whose `component` no loaded code claims is never read into a typed
  storage and never written, so it round-trips byte for byte. Rows whose
  entity does not (yet) exist are kept and attached when the key appears.
- **Old files:** a project without these tables opens; the tables are
  created on first open. Regression test: a fixture database written by
  today's code.
- **Key text is a format.** The canonical text of each `EntityKey` gets a
  golden test, because changing a normalisation rule later orphans overlay
  rows. A rule change therefore ships with a key-rewrite migration.
- Writes go through the world task to a store handle with its own
  connection, off the UI thread, batched.

Whether a binary older than this work still opens a file that has the two
tables depends on how it treats an unknown `subsystem_schema` row; Phase 3
verifies this and documents the result. (An older HEXE refusing a newer
file is the repo's existing policy for `recast.json` v2.)

This is a project file format change and needs your approval before
Phase 3 (section 15, item 4).

## 10. Phase plan

The brief's phases, adjusted for the findings. Each is one commit, green on
`cargo fmt`, `cargo clippy --workspace --all-targets -- -D warnings`,
`cargo test --workspace`.

| Phase | Scope | Visible change | Agents |
|---|---|---|---|
| 0 | This document; ingest benchmark on current code | none | main; `implementation-engineer` (benchmark) |
| 1 | `core/graph/world/`: ids, storages, relations, keys with normalisation, commands, changes, queries; unit tests, property tests, micro-benchmarks. Unused. | none | `implementation-engineer`, `qa-engineer` |
| 2 | World task in the engine; asset, findings, credentials sync and traffic ingest as plain functions; facade inside `Graph<'a>`; differential test | none | + `qa-tester` |
| 3 | Overlay tables, `subsystem_schema('graph')`, load/save, old-file fixture, unknown-component round trip, rebuild timing on 100k rows | none (format change, approved beforehand) | `implementation-engineer`, `qa-engineer` |
| 4 | Systems driven by `GraphChange`: scope marking, finding linking, Canary tracking, `Tech`; cascade and coalescing tests | none until Phase 5 | + `qa-tester` |
| 5 | Graph view, pivot popup, Map card, Proxy enrichment, Apprentice `get_entity` move to queries and `pivots(id)`; pivots become providers; store derivation for entity kinds and the facade are deleted | **yes**: per-endpoint params, method on endpoints, merged hosts, tags/notes/tech/canary rows; each asked first | all four; `ux-engineer` spec with tutorial checklist |
| 6 | Dynamic components, plugin systems task and budgets, pivot providers, Rhai bindings, example plugin, `docs/EXTENSIONS.md` | plugin pivots in menus | all four |

One checklist phase "EG — Entity graph world" with items EG0 to EG6 will be
added to `PROJECT_CHECKLIST.md` on approval, so each delegation is one
checklist item as the agent definitions expect.

Not everything in `derive.rs` and `card.rs` disappears in Phase 5: the code
serving virtual nodes (requests, lineage, sessions, values, JWTs, insertion
points) stays as the store-backed half of the query layer.

## 11. Worked example: adding `Tech`

The claim: a new component with its system is **one new module plus one
registration line**.

New file `core/graph/world/components/tech.rs`:

```rust
//! Technology seen on a port: name and version, with where it was read.

pub struct Tech { pub items: Vec<TechItem> }
pub struct TechItem { pub name: String, pub version: Option<String>, pub evidence: Evidence }

impl Component for Tech {
    const NAME: &'static str = "tech";
    fn merge(&mut self, newer: Self) { /* union by (name, version) */ }
}

/// Reads `Server` / `X-Powered-By` from an ingested response head.
fn from_traffic(msg: &IngestMsg, cmds: &mut Commands) {
    let Some(items) = sniff_headers(msg.response_head()) else { return };
    let port = cmds.upsert(msg.port_key());
    cmds.set(port, Tech { items });
}

/// Mirrors nmap's product/version when a `Service` is set.
fn from_service(world: &World, changes: &ChangeLog, cmds: &mut Commands) {
    for id in changes.set_of::<Service>() {
        if let Some(s) = world.get::<Service>(id) { /* cmds.set(id, Tech { .. }) */ }
    }
}

struct TechPivots;      // "entities with Tech offer: filter Traffic to this port"
impl PivotProvider for TechPivots { /* requires = ["tech"] */ }

pub(super) fn register(r: &mut Registry) {
    r.component::<Tech>().titled("Technology");
    r.ingest_system(from_traffic);
    r.system(from_service).after_set::<Service>();
    r.pivot_provider(TechPivots);
}
```

The one registration line, in `core/graph/world/components/mod.rs`:

```rust
builtin_components! { host, os, port, service, endpoint, /* … */ tech }
```

The macro expands each name to `mod name;` and `name::register(r);`, so the
module declaration and the registration are a single edit. Nothing else
changes: no `NodeKind` arm, no storage list, no persistence code (a
non-persistent component is rebuilt), no TUI code (Phase 5's entity card
renders components through the registered title and a generic row
formatter).

What it does **not** cover, stated plainly: a component that needs a
bespoke rendering in the card needs a TUI change, and a persistent
component adds a `version` and a serde derive in the same module.

## 12. Acceptance checks mapped to tests

| Check | Test |
|---|---|
| nmap import then proxy traffic to the same host → one host entity with data from both | Phase 2 engine test, both orders (the reverse order exercises `EntityMerged`) |
| New component + system = one module + one line | section 11; enforced in Phase 4 by building `Tech` exactly that way |
| Example plugin adds component, system, pivot without touching `hexe-core` | Phase 6: `crates/hexe-tui/tests/` native example + Rhai script; CI diff check that the commit adding them has no `crates/hexe-core` change |
| Old project file loads; unknown component round-trips | Phase 3 fixture database; overlay row with an unclaimed name, open, modify another component, close, compare bytes of the row |
| Ingest benchmark no slower than baseline | section 13, rerun in Phases 2, 4 and 6 |
| Generational id reuse, upsert dedup, relation cleanup on delete, command ordering, change coalescing | Phase 1 unit and property tests, one named test each |

## 13. Ingest benchmark

Added in this phase on unchanged code: `crates/hexe-core/benches/ingest.rs`,
`harness = false`, **no new dependency** (a criterion harness would add
several dozen crates to the lock file for one benchmark; the repo has no
benchmark dependency today, only ignored timing tests).

It measures the path a proxy exchange takes into the store, with an insert
observer attached as in production (a `CanaryEngine` with one canary using
the default forms):

| Case | What | Reported |
|---|---|---|
| `single` | 2,000 `HistoryStore::insert` calls of one exchange each | median and p95 per exchange |
| `batch256` | 40 inserts of 256 exchanges (the recorder's batch size) | median per exchange |
| `observer` | `observe_insert` alone over 10,000 exchanges | median per exchange |

Exchanges are a fixed synthetic mix (GET with a query string, form POST with
a 1 KiB body, JSON POST, each with a 4 KiB response), generated from a fixed
seed so every run inserts the same bytes. The database is a fresh temporary
file per case. The run prints one line per case and, with
`--save <file>` / `--compare <file>`, writes or checks a baseline.

Run it (cargo starts a bench binary in the crate directory, so give
`--save`/`--compare` an absolute path):

```
cargo bench -p hexe-core --bench ingest -- --runs 5 --save "$PWD/target/ingest-baseline.txt"
cargo bench -p hexe-core --bench ingest -- --runs 5 --compare "$PWD/target/ingest-baseline.txt"
```

`--compare` exits 1 when a case's median is slower than the baseline by
more than `--tolerance` percent (default 5). Only medians are judged; the
p95 is printed for information.

### Baseline (2026-11-27, `main` @ `b8bfb5d1`, release profile)

Median of 5 runs, nanoseconds per exchange. The store was on the
development box's disk, with eight other compile jobs running (load average
15 to 33), so these are loaded-machine numbers.

| Case | Median | Range of the 5 run medians | Note |
|---|---|---|---|
| `single` | 309 µs | 280 to 356 µs | p95 1.04 ms |
| `batch256` | 156 µs | 151 to 175 µs | per exchange, 256 per transaction |
| `observer` | 7.4 µs | 7.3 to 7.7 µs | Canary pass alone |

Two runs of 5 taken ten minutes apart gave `single` 328 and 309 µs and
`batch256` 160 and 156 µs. A back-to-back 3-run compare against the saved
baseline read +0.1 %, +1.5 % and −0.3 %.

What this means for the acceptance check:

- The observer is about 2 to 5 % of an insert. The copy-and-send that
  section 5.8 adds to it must stay well under one microsecond to be
  invisible; the `observer` case is where a regression will show first and
  most clearly, because it has the least noise.
- Run-to-run medians on this box move by 15 to 25 % under load, while a
  back-to-back compare agreed within 2 %. A 5 % gate is therefore only
  meaningful when the baseline and the candidate are measured back to back
  in one session (re-measure `main`, then the branch), and a single
  failing compare is rerun before it is believed. A baseline file from
  another day is not comparable.

## 14. Risks

| Risk | Mitigation |
|---|---|
| The in-memory world drifts from the store (missed event, failed apply) | The world is disposable: a "rebuild graph" action and an automatic rebuild on any apply error; the differential test of Phase 2 stays as a debug-build self-check |
| Rebuild time on large projects | Newest-first streaming, watermark, store fallback until covered; measured in Phase 3 before anything depends on it |
| Memory: endpoints and params on a crawl-heavy target | Per-port and per-endpoint caps with `N+` counts; measured at 100k rows in Phase 3 |
| Path-id explosion (`/user/1`, `/user/2`, …) | Caps now; path templating is a separate, later decision because it changes identity |
| Wrong host merges (virtual hosts, DNS rebinding) | Merge only on validated names; never on the `Host` header; merge is logged with both keys |
| Normalisation change orphans overlay rows | Key text golden tests; rule changes ship a key-rewrite migration |
| Facade changes sample order or counts | Differential test and unmodified snapshots gate Phase 2 |
| Plugin system floods the world with commands | Per-batch caps, own queue, strikes |
| `AssetStore` has no change events | Phase 2 adds a small `AssetsEvent` broadcast mirroring `FindingsEvent`, instead of the engine guessing at call sites |
| Apprentice `node_ref` strings are an MCP contract | Kept stable; entity keys get a `node_ref` mapping; covered by the existing `parse_node_ref` tests |
| Scope: a world query must never let a tool act on an out-of-scope host | `InScope` is display and filter data only. Every send, scan and orchestrate path keeps its own scope check at the point of action, unchanged |

## 15. Decisions (settled by the user, 2026-11-27: all as recommended)

1. **D0.2 is amended.** The graph becomes an in-memory world derived from
   the store and kept current by events (section 4.1). Store rows stay the
   only truth; there is still no materialised graph of store-backed data on
   disk.
2. **Requests stay out of the world** (4.2): transactions, param values,
   JWTs, insertion points and sessions remain store-derived.
3. **Port and Service are one entity** with two components (4.5).
4. **Overlay tables in `history.sqlite`** (section 9): an additive project
   file format change, built in Phase 3.
5. **Param identity becomes per endpoint** (`(endpoint, location, name)`)
   and endpoints gain a method. Visible in Phase 5.
6. **Hosts merge on recorded names.** As first approved: only on
   "validated" names. *Amended by the user on 2026-11-27* after the
   correction in 3.5 ("validated" is a syntax check, not a verification): a
   recorded name of a host that scope's `NormHost` accepts aliases that
   host, whatever its source and whether or not it passes the strict
   syntax, as today's lookup already joins it. One rule decides graph
   identity: scope's host normaliser. The card names which name joined two
   things and its source; `ptr` and `certificate` are marked `claimed`.
7. **`Tech` is built in Phase 4** as a new passive component and system
   (4.4, section 11), shown nowhere until Phase 5.

Also accepted as proposed: no `slotmap` or criterion dependency; an
`RwLock` world with one writer task (5.7); plugin systems on their own task
(section 6); checklist phase EG.

**Phase 5 decisions (user, 2026-11-27, spec `docs/ux/entity-graph.md`):**
all six proposals accepted as recommended: merged hosts (P1), endpoints
with a method (P2), params per endpoint and location (P3), new read-only
rows (P4), tags and notes shown (P5), live refresh (P6). Answers: the Map
tree **expands** a multi-method path into one row per method; **no** tags
on tree rows; editing tags and notes comes **later** as item EG5b; updates
arrive **live**; the Apprentice's `get_entity` carries **tags, never
notes**; tags are **folded** to lower case when stored; a recorded name
with unusual characters **joins** its host (decision 6 above).

Still asked when they come up: any config key, and anything visible that
the spec does not cover.
