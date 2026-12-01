# Entity graph

> Core bet #1 and HEXE's identity: **one place where an entire engagement lives**, so any
> finding, host, param, cookie, JWT, credential or request pivots to any other. Since EG5 the
> graph is **the engine's in-memory world**: hosts, ports, endpoints, params, credentials and
> findings are entities derived from the one converged engagement DB and kept current as it
> changes; what the world never holds (requests, values, JWTs, sessions) is still read from the
> store at the moment you ask. The store stays the truth.

Spec: `docs/hexe-spec.md` §4, `docs/ux/entity-graph.md`. Design: `docs/arch/entity-graph-ecs.md`. Engine: `crates/hexe-core/src/graph/` (the world in `graph/world/`, the read API in `graph/view/`). UI: `crates/hexe-tui/src/tools/target/graph.rs`. Layout spec: `docs/ux/menu-layout.md` §7.

---

## Purpose

HEXE answers "where did this param ever appear?" and "what else is on this host?" without
manual cross-referencing, by construction: every surface records into **one store** (F1/F5), so the relationships between
entities are already present as columns and foreign keys. The entity graph surfaces them as a
navigable layer with three pillars:

- **Pivot** — stand on any node, one keypress → every sensible next action
  (`actions(node.kind) ∩ scope ∩ available-tools`).
- **Reverse enrichment** — a captured request is annotated from everything else the store already
  knows ("this host also has 445 open; this cookie decodes as a JWT with `alg=none`").
- **Orchestration-from-node** — select a host/service and fire the right next tool, whose output
  ingests back into the store and so re-appears as neighbours once the world takes it in.

## How it works

### The world, and the store half

`hexe_core::graph` (`crates/hexe-core/src/graph/mod.rs`) keeps one in-memory `world::World` per
project behind `SharedWorld`, written by one task in the engine (`engine/world.rs`): the asset,
findings and credential syncs and the history insert observer turn store rows into commands
(`graph/feed.rs`), and the world's systems derive scope markers, finding links, Canary sightings
and technology from what changed. Tags, notes and plugin components are the only saved world
data (`graph/overlay/`).

Every screen and the Apprentice read it through **one API**, `graph::view::WorldGraph`
(`graph/view/mod.rs`): `roots`, `facets`, `resolve`, `focus`, `neighbors`, `pivots`, `card`,
`enrich`, `select` and the Apprentice's `digest`, each addressed by an `EntityRef` (a durable
entity key, or an old `NodeId` for what the world never holds). A read of the world is one short
synchronous section that copies out what it needs; the UI thread never takes the lock. A
project-wide param name (`param:<name>`) is looked up through the world's by-name key index
(O(matches)), never a walk of every param. The `digest` escapes every text value it carries
(control, ESC, bidi, zero-width as visible `\xNN`/`\u{…}` escapes, 128 chars each) and
never carries the user's note.

What the world never holds is a **virtual node**, answered by querying the store at read time
over the F5 indexes (`entries_parent_id`, `entries_origin`, `entries_session`,
`entries_host_port`, …): requests and their lineage, sessions, param values, cookies by name,
JWTs, insertion points, and two aggregates (a path on an origin, a project-wide param name). That
store half (`graph/derive.rs`, `graph/card.rs`, `graph/select.rs`) is private to the module and
only the world read API calls it; it also answers a host, service, credential or finding the world
does not hold yet (while it builds). Because a busy engagement store can hold 100k rows, every
store read is **capped**: `graph::Caps` bounds the neighbour sample, the count probe, the param
cap and the findings scan, and a count that hits its cap is reported as `Count::AtLeast(n)` → an
`N+` chip rather than a full scan that would hang the UI. While the world is still building,
counts from it are lower bounds too (`building`).

### Nodes

`NodeKind`/`NodeId`/`Node` (`graph/node.rs`) are the shared vocabulary of nodes (inside an
`EntityRef::Node` for the virtual ones): one typed variant per spec node kind — `Request`,
`Host`, `Service` (host+port), `Endpoint` (origin+path), `ParamName`, **`ParamValue`** (distinct
from its name, keyed with the name so identical values stay distinct), `Cookie`, `Jwt`, `Cred`,
`Finding`, `InsertionPoint` (request + taxonomy label), `Session`. Hosts/services/creds derive from
the asset rows; endpoints/params/cookies/JWTs from the parsed request and `messages` blobs; findings
from the findings store. A `Node` carries a display `label` and optional `detail` (`200 ·
shop.example`, `alg=none`); the `NodeId` is enough to re-query — identity is `(kind, key)` across
subsystems (menu-layout §7.4), never a bare row id.

### Typed edges

`EdgeKind`/`Edge`/`EdgeGroup`/`Neighbors` (`graph/edge.rs`) are the typed relations, each a column
read or bounded query, **never a stored adjacency list**. They come from four sources: **lineage**
(`ResendOf`/`ResentAs` over `parent_id`), **origin/producer** (`ProducedBy`/`AlsoProduced` over
`origin_ref`), **appeared-in / structure** (`OnHost`, `HasService`, `RequestTo`, `AppearedIn`,
`CarriesParam`/`CarriesCookie`, `HasValue`/`OfParam`, `DecodesAsJwt`, `HasInsertionPoint`,
`SameSession`, `HasCredential`/`AppliesToHost`), and **finding ↔ request**
(`HasFinding`/`FindingOf`). The spec's slogan holds literally in the code: *"finding → request is
just one edge type."* Each `EdgeGroup` carries a bounded sample plus a `Count` total, so the UI can
render "open port (3)" with three rows, or "500+" when capped.

### Pivot

`Pivot`/`PivotAction`/`PivotGroup` (`graph/pivot.rs`) are **data-only** suggestions; the TUI
interprets them. `WorldGraph::pivots(ref)` asks every **pivot provider** whose required
components the entity has (`graph/world/pivot.rs`; the built-ins live with their component
modules, and a loaded plugin's rows come through the plugins' adapter on the same registry, as
`PivotAction::Plugin`), grouped into
Send/Scan/Related/Evidence/Enrich/Orchestrate (menu-layout §7.2), "every sensible next action":
`FilterHistory` (a serialisable `HistoryFilter` subset), `FocusNode`, `OpenRequest`/`OpenFinding`,
`SendToRecast`/`SendToRitual`/`SendToComparer` (never auto-sends — rule 9), `RevealInsertion`,
`OpenInTransmuter` (e.g. a JWT to decode), `FocusService`, and `Orchestrate`. This *generalises* the
pre-existing service-only `ActionRegistry::actions_for` to every node kind.

**In the UI**, `ToolView::graph_node() -> Option<EntityRef>` names the most specific ref the
tool's selection stands on: Proxy/Logger/Scanner/Canary/Comparer rows (a request), Findings rows,
Target services, a Map row (a method row is its method endpoint), a Graph view row (its own
entity), and request-editor selections (`graph::node_for_selection`; a param or cookie name is
resolved against the world off the UI thread to that request's endpoint param). `.` opens the
context menu led by the ref's pivots as its first section (`menu::pivot_entries`) — a muted
`loading…` row until the off-thread `EngineNotice::Entity` answers, then folded in. Every reader
the engine builds asks the world task's **live** provider registry (built-ins + plugins), so a
plugin's rows reach the popup, the Graph view and the card. The pivot carries a `Count` chip per
summarised set.

### Reverse enrichment

`WorldGraph::enrich(request)` (`graph/view/enrich.rs`, `EntityEnrichment`) annotates a focused
request from everything else — open ports on the host, the request's endpoint params and how
often they were seen here and elsewhere, a cookie that decodes as a JWT, lineage, a canary that
came back — with **no insert-time writes**. In the UI this feeds the muted `derived · …` line
above the Proxy request editor (`graph().entity_enrich(id)`) and the Graph view's enrichment
panel.

### Orchestration-from-node

A host/service node's **Orchestrate** group offers `PivotAction::Orchestrate(OrchestrateTarget)`
rows — one per *matching, available* service action, mapped by the existing `ActionRegistry` and
filtered by the Run ▸ availability probe (`graph::Orchestration`). Selecting one fires it through
the **ordinary** Target › Services Run ▸ path — prepare → scope-confirm → argv-review → job — never
a second runner and never an unreviewed argv. The tool's output ingests into the asset/findings
stores, which the world syncs from, so new ports/creds/endpoints appear as neighbours: **the
graph is still derived from the store even as orchestration feeds it.** Out-of-scope hosts are
never offered the pivot.

### Target › Graph view

`target::graph::GraphView` / `View::Graph` (`crates/hexe-tui/src/tools/target/graph.rs:59`) is the
dedicated canvas (menu-layout §7.3): a focused node with its typed neighbour groups, reverse
enrichment, facet counts and a clickable breadcrumb trail (`GRAPH_CRUMB` hit →
`GraphView::go_to_depth`). `Enter` drills in (`focus`), `Esc`/`Left` goes back; at ≥120 columns it
lays out three columns (breadcrumb/facets · neighbours · detail/enrichment). It is pure
render + hit-test; the engine reads the world off-thread via `EngineHandle::graph()`.

**EG5: the Graph view reads the world** (`docs/ux/entity-graph.md` P1–P6). Its standing node
and breadcrumb hold `EntityRef`s (`hexe_core::graph::view`), asked through
`graph().entity_roots()` / `entity_focus(ref)` and answered by `EngineNotice::Entity`; for a
host, port, endpoint or param the focus answer also carries the card facts shown under the
breadcrumb (`FocusFacts`: the join, tags, note, `+N elsewhere`), so one request is enough. What
you see:

- **One host per machine (P1).** A scanned address and the names that joined it are one entry;
  a muted `joined by name <name> (<source>[ · claimed]): scan + traffic` line says which name
  did it (`claimed` for `ptr`/`certificate`). A host the world refuses reads `Not tracked as a
  host · <reason>`.
- **Endpoints carry a method (P2).** A host or port lists an `endpoint (n)` group of
  `METHOD /path` rows (`N requests`, or `unseen · <tool> <status>` for a method only a tool
  found); standing on a path lists its methods. Methods come in the Map tree's order
  everywhere (`GET HEAD POST PUT PATCH DELETE OPTIONS`, then the rest by bytes;
  `surface::method_order`). The facet `endpoints` counts method + path.
- **Params per endpoint (P3).** An endpoint's `param` rows carry `+N elsewhere` on the right
  when the same name sits on other endpoints (dropped first when the row is short); a param
  lists `appeared in` (`METHOD /path · location · N requests`) and `same name elsewhere`.
  A location is one word everywhere (`query`, `form`, `json`, `multipart`, `xml`,
  `cookie`; `graph::view::location_label`), never a taxonomy spelling.
- **Sources** name what reported an entity: the traffic tool (`proxy`, `recast`, …), `nmap`
  for a scan, or the asset row's own source (`ffuf import`).
- **Canary (P4)** shows as `reflects in` groups; **tags and note (P5)** as muted `tags  #a #b`
  and `note  first line…` lines under the breadcrumb.
- **Editing tags and notes (EG5b, P5b).** On a host, service, endpoint or param the `tags` and
  `note` lines are always there (`none · click to edit` when empty) and a click opens the tags
  or note dialog on the standing entity; the context menu's `Edit` group (`Tags…`, `Note…`)
  and the palette (`graph.tag_add`, `graph.tag_remove`, `graph.note_edit`, no default chord)
  reach the same dialogs. The tags dialog lists the tags (select one, `[ Remove ]`), takes a
  new one in `Add:` and says on its hint line why a tag is refused (folded to lower case,
  1 to 32 characters, a letter then `a-z 0-9 - _ . :`, 256 at most, no duplicate); a tag is
  saved when it is added. The note dialog counts bytes (16 384 at most), saves on `[ Save ]`
  and asks before saving it empty. `Esc` closes either with no change. Every edit goes
  through `EngineHandle::graph().entity_tag_add` / `entity_tag_remove` / `entity_note_set`
  to the world task (the one writer) and the overlay, and comes back to every view as the
  usual graph-changed refresh. Findings, credentials, requests and other store-derived nodes
  take no tags; the Apprentice sees tags, never the note.
- **Live (P6).** `EngineNotice::GraphChanged` re-asks the standing query; `tools::live` parks
  the answer and applies it at most twice a second, never while the left mouse button is held,
  a menu or a dialog is open, or a wheel burst runs (the app hands a tool what only it sees,
  `ToolCx::held`), keeping the selected entity on its screen row. The Map card follows the same
  rules. New rows get a `+` (cleared
  by the next key or click, or after 8 s) and an `N new ↓` badge (a button) when off screen.
  While the world reads history the facets read `facets (so far)` with `N+` counts, and after
  400 ms `↻ reading history`. Each row's hit carries a stable id, so a click acts on the row
  the last frame drew, whatever an update moved there since. The whole answer is parked with
  its rows (facets, facts, crumb label), so nothing in the view moves while a gesture or the
  command palette holds it. A row under the standing host is keyed by its key below that
  host, so a scan import that merges the traffic host into the scanned one (re-keying every
  child) marks only what the join added.

Every label, detail and fact goes through the escape model (`ui::escape`). The popup's title
names the ref (`Pivot · GET /login` for a method endpoint, spec P2).

## Design choices & rationale

- **Derived, never a second truth (D0.2, EG).** The engagement is one converged SQLite DB with
  `parent_id`/`origin_ref`/`session_id` lineage columns. The world is built from it and kept
  current by one writer; it is rebuilt from the store when rows go away, and only tags, notes and
  plugin data are saved. Virtual nodes are still read from the store when asked. (Before EG5 the
  whole graph was derived per query; that derivation for hosts, ports, endpoints, params,
  credentials and findings was removed once every reader moved to the world.)
- **Bounded, never unbounded.** A pivot must feel instant on a 100k-row store, so every derivation
  caps its scan and reports `N+` rather than blocking for an exact count. Correctness of the *shape*
  (which neighbours exist) beats completeness of the *count*.
- **`ParamName` and `ParamValue` are distinct nodes.** The value is keyed with its name, so "where
  did the value `admin` appear" and "where did the `role` param appear" are different questions with
  different answers — the whole point of a cross-surface graph.
- **Pivots are data, the TUI decides.** `PivotAction` is pure engine data (rule 1); the TUI maps it
  onto navigation/send-to-tool. This keeps the graph engine-testable and the UI thin.
- **Orchestration reuses the existing Run ▸ path.** No second tool runner, no new unreviewed-argv
  surface: orchestration-from-node is the ordinary scope-confirmed, argv-reviewed service action,
  just reached from a node (M9c; QA-1213). Results flow back as nodes automatically, closing the loop.

## Use cases

- **Capture → pivot.** On a proxy row, `.` → "Same host (14)", "Requests carrying `token`",
  "Open in Recast", "Reveal insertion points" — jump anywhere the engagement touches.
- **Finding → request → everything.** From a finding, walk to its triggering request, then to the
  host, then to that host's open ports and creds.
- **Plugin pivots.** A plugin that tags hosts with a component offers its own row on every host
  carrying it, in the same popup.
- **Enrich a capture.** The `derived · 445 open · cookie decodes as JWT (alg=none)` line appears the
  moment you open a request, with no scan.
- **Orchestrate from a host.** Select a service with 445 open → fire nxc through the normal Run ▸
  path; its SMB results show as neighbours on the next derivation.

## See also

- [Home](../Home.md) · [Architecture](../01-Architecture.md) · [Tutorials & workflows](../10-Tutorials.md)
- [Transaction store](store.md) — the one converged DB the graph is a view over; the lineage columns are its edges.
- [Scanner](scanner.md) — a scan Issue promotes to a `Finding` node; pivots offer Reveal/Quick-scan.
- [Canary](canary.md) — rides the same insert hook and store; a canary hit is reachable as evidence.
- [Tools, Target & Services](tools-target.md) — the `ActionRegistry` orchestration reuses; the Graph view lives in Target.
- [Apprentice](apprentice.md) — reads the graph to reason; the scope gate the graph enforces also cages the agent.
- Reference: `docs/audit/reference/graph.md` · `docs/ux/menu-layout.md` §7 · `docs/hexe-spec.md` §4.
