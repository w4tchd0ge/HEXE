# Transaction store

> Subsystem page · part of the [HEXE Wiki](../Home.md). See also
> [Architecture](../01-Architecture.md) and the sibling
> [Proxy & capture](proxy.md), [Scope, net & certificates](scope-net-cert.md),
> and [Oracle / OAST](oracle.md) pages. Source is cited `path/file.rs:line`.
> Companion reference: [`docs/audit/reference/storage.md`](../../audit/reference/storage.md).

## Purpose

The one SQLite engagement database: a single file (`<project>/history.sqlite`)
that holds every HTTP exchange from every surface, the findings, and the
discovered assets — so "archive or share this engagement" is "copy one file," and
cross-surface search and [Canary](canary.md) tracking come for free.

## How it works

**One log, many views (G3).** Module doc `history/mod.rs:4-6`. Proxy, Recast,
Ritual and the Apprentice all *insert into* and *view over* the same transaction
table, discriminated by a `source` column. `HistoryStore`, `FindingsStore` and
`AssetStore` each open their **own** connection on the one file (WAL);
`HistoryStore` owns `PRAGMA user_version`, while findings and assets track their
schema version in a shared `subsystem_schema(name, version)` table, so the three
migrate independently. `application_id` is `hxhi` (`history/schema.rs:21`).

**`entries` — one row per exchange** (`history/schema.rs:26-57`): a monotonic
`id`, `source`, timing set (`started_us`/`connect_us`/`tls_us`/`ttfb_us`/
`total_us`, microseconds), `client_addr`, `scheme`/`host`/`port` (the **target**
port), `method`/`url`/`http_version`/`status`, `req_len`/`resp_len`, `mime`,
`comment` (the per-row note) and `highlight`. Indexed on host, status, mime,
source, started, host-NOCASE (v5) and `entries_url` (v6, used by
`newest_response_for_url` for the R6 image policy).

**`messages` + content-addressed `blobs`** (schema v7, F1): `messages(id FK→entries,
req_hash BLOB, resp_hash BLOB)` points at `blobs(hash PK, len, bytes, refcount)`
— request/response bodies stored once, keyed by SHA-256, **deduped and
refcounted** (orphans GC'd on delete; `store.rs store_blob`). Identical bodies
(Recast/scanner near-identical resends) collapse to one row with a bumped
refcount, making `parent_id` lineage a cheap pointer. The v7 migration rewrote the
old one-inline-copy-per-id layout once.

**FTS5 trigram search.** `entries_fts` (`history/schema.rs:69`) is an FTS5 virtual
table over `url, host, heads` with the **`trigram` tokenizer** — case-insensitive
substring search over URL/host/headers. Bodies are scanned, not indexed (CLAUDE.md
History decision). This is the one cross-surface search box.

**Lineage columns (the entity-graph edge substrate, F1/schema v7).** Added to
`entries`, all nullable + indexed, round-tripped on `HistorySummary`:
- `uuid` — random v4 alongside the monotonic `id`, `UNIQUE`, a stable
  cross-engagement id.
- `listener_port` — the operator (8080) vs Apprentice (8081) **listener** the row
  came through, distinct from the target `port`; `source`+`listener_port` keep
  operator and agent traffic auditable.
- `session_id` — cookie-jar / flow grouping.
- `origin_ref` — the scan+check+step, or the Recast tab, that produced the row: an
  edge from a transaction to its producer.
- `parent_id` — resend/mutation lineage ("mutation of X" as a pointer).

**`ToolSource`** (`history/mod.rs:85`): `Proxy`, `Recast`, `Ritual`, `Scanner`,
`Extension`, `Tool(String)`, plus `Apprentice` (F1). Schema v3/v4 retag legacy
`repeater→recast` / `intruder→ritual` rows in place (`schema.rs:104-108`), per the
witch-theme renames in CLAUDE.md.

**F5 convergence — findings & assets folded in.** F1 gave the traffic store the
lineage columns and deduped blobs; **F5 then physically merged the findings
(`hxfi`) and assets (`hxas`) tables into this one file** as namespaced tables (not
a view layer). `FindingsStore`/`AssetStore` keep their public APIs but operate on
the shared DB, so a [graph](graph.md) node query resolves across traffic/findings/
assets **without a cross-file join**. The lone table-name collision (`blobs` in
both history and findings) was disambiguated — findings' became `findings_blobs`.
A pre-F5 project with separate `findings.sqlite`/`assets.sqlite` is absorbed once,
losslessly, on open (`FindingsStore::absorb_legacy`/`AssetStore::absorb_legacy`:
ATTACH, copy rows and blob bytes byte-exact, retire the old file to `.pre-f5`).
Only the OAST store (`hxoa`, see [oracle](oracle.md)) stays a separate file,
out of F5 scope.

**Graph overlay (EG3).** The entity graph is derived from the tables above and is
not stored. The exception is what no table holds: tags and notes on an entity,
plugin components and plugin relations. They live in two more tables of this
file, `graph_components(entity_key, component, version, value)` and
`graph_relations(from_key, kind, to_key)` (`graph/overlay/store.rs`), versioned by
a `subsystem_schema('graph', 1)` row and written by a fourth connection
(`GraphOverlayStore`). A row is keyed by the entity's durable key text
(`host:ip:10.0.0.5`), written one at a time and never rewritten as a set, so a
row this build does not understand (an unknown component, a newer version) stays
byte for byte. A project without the tables gets them on open; a file whose
`graph` version is newer opens without the overlay, and nothing in it is changed.
The other stores read only their own `subsystem_schema` row, so an older HEXE
opens a file that has these tables and ignores them.

**The `InsertObserver` hook.** `HistoryStore::insert` (`store.rs:202`) is the sole
traffic-insert path. After the transaction commits and *outside* the DB lock, an
optional observer is called with each row's raw request/response bytes
(`InsertObserver` trait, `store.rs:81`; installed once at project open via
`set_insert_observer`, `store.rs:229`). The store itself knows nothing of canaries
— **Canary (M7) rides this one hook** to run its Aho-Corasick pass at insert time,
so every producer's traffic is scanned at the one choke point. Implementations
must be quick and non-blocking.

**Recorder & handle.** `HistoryRecorder` (`history/recorder.rs:118`) drains
`EngineEvent`s off the fan-out and batches them into `insert`. `HistoryStore`
(`store.rs:53`) is an async wrapper over a mutex'd `rusqlite::Connection` on a
blocking pool, with a separate WAL read connection (`store.rs:60-62`);
`subscribe()` gives the UI a `broadcast::Receiver<HistoryEvent>` of new row ids,
and `query`/`query_seq` back the sitemap and logger views.

## Design choices & rationale

- **One store so cross-surface search & Canary are free** (spec §2 Decision 1;
  CLAUDE.md G3): proxy / Recast / scanner / Apprentice are *producers into* and
  *views over* one transaction table. Search spans every surface with no joins;
  Canary attaches at the single `insert` hook, not per-surface.
- **One engagement file (F5)** — archive/share is a single file; a graph query
  resolves findings↔request↔host without cross-file joins. OAST stays separate
  (out of F5 scope) because a hit reveals target IPs and its lifecycle differs.
- **Content-addressed, deduped, refcounted blobs** (F1) — near-identical resends
  from Recast/scanner cost one blob row, so `parent_id` lineage is a cheap pointer.
- **FTS5 `trigram`** — case-insensitive *substring* search without a per-query
  `LIKE %…%` scan; bodies scanned not indexed keeps the index small.
- **`listener_port` distinct from target `port`** — keeps agent traffic (8081)
  auditably quarantined from operator traffic (8080).
- **`application_id`s kept as `trwl`/`hxhi` opaque tags** — new ids would make
  every existing file look foreign (CLAUDE.md rename note).

## Use cases / when you'd use it

- Full-text pivot: find every request touching a host/param/token across proxy,
  Recast and Ritual at once.
- Build the [entity graph](graph.md) — the lineage columns are its edges.
- Attach [Canary](canary.md) token tracking with zero per-surface wiring.
- Hand an engagement to a teammate as one SQLite file.

## See also

- [Proxy & capture](proxy.md) — the `HistoryRecorder` producer path.
- [Scope, net & certificates](scope-net-cert.md) — `set_scope` installs the
  `hexe_in_scope` SQL fn for `in_scope_only` filtering.
- [Oracle / OAST](oracle.md) — the one store that stays separate (`hxoa`).
- [Entity graph](graph.md) · [Canary](canary.md)
- [Architecture](../01-Architecture.md) · [Home](../Home.md)
- Reference: [`docs/audit/reference/storage.md`](../../audit/reference/storage.md).
