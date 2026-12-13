# HEXE — Storage subsystem reference (audit Phase 2)

*As of 2026-11-14. Functional reference for the transaction/traffic store and the
config/plaintext store. Every item is cited `path/file.rs:line` against branch
`main` (lines at time of writing) or marked **UNVERIFIED**. Each row is tagged
**EXISTING** (built today) or **NEW-PER-SPEC** (implied by `docs/hexe-spec.md`
§2/§3, not yet built).*

Companion: the entity graph is a *view* over this store — see `graph.md`.
Spec north star (§2 Decision 1): proxy / Recast / scanner / Apprentice are all
*producers into* and *views over* **one** transaction table.

---

## 0. Store topology (where the bytes live)

**EXISTING — ONE engagement DB file (F5), plus the OAST DB.** Since F5 the
traffic store *is* the single engagement DB: it additionally holds the findings
tables and the assets tables, so "archive/share this engagement = a single
file" (spec §2/§3, §12 "Settled 2026-11-15"). Only OAST stays separate (not in
F5 scope). Paths assembled in `crates/hexe-tui/src/engine/mod.rs`:

| Store | File | `application_id` | Schema cite |
|---|---|---|---|
| **Engagement DB** = History (traffic) **+ findings tables + assets tables** | `<project>/history.sqlite` | `hxhi` `0x68786869` | `history/schema.rs:21` |
| OAST interactions | `<project>/oast/…` | `hxoa` `0x6878_6f61` | `oast/store.rs:78` |

`HistoryStore`, `FindingsStore` and `AssetStore` each open their **own
connection** on the one file (same path, WAL). History owns `PRAGMA
user_version`; findings and assets keep their schema version per-subsystem in a
shared `subsystem_schema(name, version)` table, so the three migrate
independently without clobbering one another. The only cross-schema table-name
collision (`blobs`, in history and findings) is disambiguated — findings' is
`findings_blobs` (history has no `blobs` table since v9); every other findings/assets table name is already unique in
the file. A foreign/newer file is still refused, never migrated
(`history/schema.rs`, `findings/store.rs migrate`, `assets/store.rs migrate`,
`oast/store.rs`).

> **EXISTING — single-store convergence (§2 Decision 1 + §4, F5) — BUILT
> 2026-11-15.** F1 (2026-11-14) first gave the traffic store the lineage
> columns (`parent_id`/`origin_ref`/`session_id`), `uuid`, the `listener_port`
> audit column, the `apprentice` source, and content-addressed/deduped blobs —
> the edge substrate the graph needs. **F5 then folded findings (`hxfi`) and
> assets (`hxas`) into that one file** as namespaced tables (physical merge, not
> a view layer): `FindingsStore`/`AssetStore` keep their public APIs unchanged
> but operate on the shared engagement DB, so a graph node query (`graph.md §
> node model`, M9) resolves across traffic/findings/assets **without a cross-file
> join**. A pre-F5 project with separate `findings.sqlite`/`assets.sqlite` files
> is absorbed **once, losslessly** on open (`FindingsStore::absorb_legacy` /
> `AssetStore::absorb_legacy`: ATTACH the old file, copy every row with ids and
> relationships intact and blob bytes byte-exact, then the engine retires the
> old file to `<name>.pre-f5`). A standalone findings/assets file opened directly
> still works (dual-mode `migrate`, classic `user_version` scheme). **OAST
> (`hxoa`) stays a separate file** — out of F5 scope; folding it (or exposing it
> as an interaction-node view) remains a later step if M9 needs it.

---

## 1. Traffic store — History (`hxhi`, the shared transaction log)

Module doc "One store, many views (G3)" `history/mod.rs:4-6`. This **is** the
spec's shared transaction log for the surfaces that exist: proxy, Recast, Ritual
all insert here, discriminated by `source`.

### 1a. Schema — `entries` table **EXISTING** `history/schema.rs:26-57`
One row per HTTP exchange. Columns: `id` (INTEGER AUTOINCREMENT, monotonic only),
`source`, `exchange_id`, timing set `started_us`/`completed_us`/`connect_us`/
`tls_us`/`ttfb_us`/`total_us` (microseconds), `client_addr`, `scheme`, `host`,
`port` (**target** port, not operator/agent listener), `method`, `url`
(full path+query, no separate `path` col), `http_version`, `status`,
`req_len`/`resp_len`, `mime`, `media_type`, `title`, `has_params`, `tls`,
`outcome`, `error`, `req_truncated`/`resp_truncated`, `oversize`, `comment`
(the spec's `note`), `highlight`. Indexes on host, status, mime, source,
started (`:59-63`), host-NOCASE (v5 `:107`), `entries_url` (v6 R6 `:115`,
used by `newest_response_for_url` — see `graph.md § reverse-enrichment` and R6).

- **REPLACED in v9 (PS3) — F1's `messages` + `blobs`** (v7–v8:
  `messages(id, req_hash, resp_hash)` → whole-message `blobs(hash PK, len,
  bytes, refcount)`, SHA-256 deduped). Schema v9 stores **pieces**
  (`history/migrate_pieces.rs` `CREATE`, design `docs/design/piece-store.md`):
  - `head_pieces(id AUTOINCREMENT, hash, refcount, bytes)` — one row per
    distinct header line (start line and terminator included), raw.
  - `pieces(id AUTOINCREMENT, hash, codec, len, refcount, bytes)` — body
    chunks cut by a content-defined chunker; `codec` 0 raw, 1 zstd, 2 raw and
    *pending* (the background packer's to-do list, partial index
    `pieces_pending`). Both keyed by SHA-256 (indexed on its first 8 bytes,
    compared in full), refcounted, collected at refcount 0; ids never reused.
  - `messages(id FK→entries, req_recipe BLOB NOT NULL, resp_recipe BLOB)` —
    a *recipe* is `varint(head count) ++ head-line ids ++ body ids`, ids as
    LEB128 varints with runs of consecutive ids folded into one entry
    (`pieces/recipe.rs`); reassembly is concatenation, checked against
    `entries.req_len`/`resp_len`.
  - The v8 → v9 migration copies the file to `<name>.pre-pieces` first
    (`VACUUM INTO`), rewrites and re-reads every message against its old
    SHA-256 in one transaction, and rolls back on any mismatch.
- **EXISTING — `entries_fts`** `history/schema.rs`: FTS5 virtual table over
  `url, host`, `trigram` tokenizer (case-insensitive substring). Since v9 the
  header lines are indexed once each in the contentless **`head_fts`** (rowid
  = `head_pieces.id`); bodies are scanned piece by piece, not indexed. Powers
  cross-surface search (used by `graph.md § sitemap`).
- **EXISTING — WebSocket tables** `ws_connections` + `websocket`
  `history/schema.rs:72-110`, linked to the upgrade exchange's entry row.
- `SCHEMA_VERSION`/`MIGRATIONS` in `PRAGMA user_version` `history/schema.rs:24,119`;
  v3/v4 retag `repeater→recast`/`intruder→ritual` in place (`:104-108`).

> **EXISTING (F1, schema v7) — transaction-row columns (§3 "Transaction row
> [locked]").** Added to `entries` as the entity-graph *edge substrate*
> (`graph.md § edges`); all nullable + indexed (`history/schema.rs` v7
> migration), round-tripped on `HistorySummary` (`history/mod.rs`):
> - `uuid` alongside the monotonic `id` (§3 "monotonic + uuid"): random v4, minted per insert (`store.rs new_uuid`), backfilled for migrated rows, `UNIQUE`. Stable cross-engagement id.
> - `listener_port` — the operator(8080)/apprentice(8081) **listener** the row came through, **distinct** from the destination `port` (still the target port). `source`+`listener_port` keep operator vs agent traffic auditable.
> - `session_id` — cookie-jar/flow grouping. Groups rows of one logical flow; consumed by `graph.md § nodes` (session node) and Apprentice isolation.
> - `origin_ref` — scan+check+step, or the Recast tab, that produced the row: an **edge** from a transaction to its producer; `graph.md § edges` reads it. (Findings' `Origin{kind,reference}` (§2) is a separate, findings-only pointer.)
> - `parent_id` — resend/mutation lineage; "mutation of X" is a cheap pointer, read by `graph.md § pivot` lineage walks.
> - `source = apprentice` — a fifth `ToolSource` producer (`ToolSource::Apprentice`, `history/mod.rs`). §11 agent traffic quarantined by tag + `listener_port`.

### 1b. Store handle — `HistoryStore` **EXISTING** `history/store.rs:53`
Async wrapper over a mutex'd `rusqlite::Connection` on a blocking pool.

| Symbol | Cite | Contract (inputs → effect) |
|---|---|---|
| `StoreOptions` | `store.rs:26` | row/body caps, WAL etc. for `open`. |
| `HistoryStore::open(path, opts)` | `store.rs:96` | open/migrate a per-engagement file → handle (or `HistoryError`). |
| `open_in_memory(opts)` | `store.rs:102` | ephemeral store (tests). |
| `set_scope(scope, empty_means_everything)` | `store.rs:177` | install `SharedScope` for the `hexe_in_scope` SQL fn (`schema.rs:126`). See `graph.md § scope`. |
| `subscribe()` | `store.rs:191` | `broadcast::Receiver<HistoryEvent>`: the UI learns of new row ids here, not from full-body events (see §1d). |
| `insert(Vec<NewEntry>)` | `store.rs:202` | write exchanges → `Vec<HistorySummary>`; the sole traffic-insert path. **Canary & reverse-enrichment hook here** — see `graph.md § reverse-enrichment`. |
| `query(HistoryQuery)` | `store.rs:209` | filtered/sorted summaries. Backs sitemap & logger views (`graph.md § sitemap`). |
| `query_seq(...)` / cursor | `store.rs:221`, `query.rs:124 HistoryCursor` | keyset pagination. |
| `count` / `len` / `is_empty` | `store.rs:231,237,270` | row tallies. |
| `tally` / `tally_matching` | `store.rs:247,260` | `(count, newest id)`. |
| `get(HistoryId)` | `store.rs` | full `HistoryRecord`; since v9 the messages are reassembled from their recipes' pieces. |
| `for_each_message_with_target(cap, f)` | `store.rs` | the scanner's passive history walk (SC2): each row's target and messages cut at `cap`, pages of 200 rows or 8 MiB. Since v9 each message is put together from its recipe, reading only the pieces `cap` needs (it never reads a `blobs` value: there is none). |
| `open_with_progress(path, opts, f)` | `store.rs` | `open`, reporting a v8 → v9 migration (`MigrationProgress`: backup, rows, packing, verifying, finished with sizes). |
| `pack_pending()` | `store.rs` | packs every pending body piece now (the background packer does it otherwise). |
| `request_heads(...)` | `store.rs:284` | head bytes without full body. |
| `newest_response_for_url(...)` | `store.rs:302` | exact scheme/host/port/url lookup (R6 image policy). Consumed by `graph.md § reverse-enrichment`. |
| `set_comment(id, Option<String>)` | `store.rs:315` | the spec's per-row `note`. |
| `set_highlight(id, …)` | `store.rs:330` | row colour tag (stand-in for spec `tags`). |
| `delete(Vec<HistoryId>)` / `clear()` | `store.rs:347,353` | remove rows (CASCADE to messages/ws). |

### 1c. Row/query types **EXISTING**
`history/mod.rs`: `HistoryId(i64)` `:75`; `ToolSource{Proxy,Recast,Ritual,Scanner,
Extension,Tool(String)}` `:85` with `as_db`/`from_db` `:102,114` (no `apprentice`);
`Highlight` `:145`; `MimeKind` `:205`; `HistoryOutcome` `:298`; `EntryTimings`
`:346`; `HistorySummary` `:359` (+ `origin()` `:421` — a derived `scheme://host:port`
string, see `graph.md § sitemap`); `HistoryRecord` `:437`; `HistoryEvent` `:451`;
`HistoryError` `:475`. Insert payload `NewEntry` `history/entry.rs:22` (+ `new`
`:51`, `from_exchange` `:79`). Query builder `HistoryQuery` `history/query.rs:219`,
`HistoryBase` `:150` (one base per logger view), `SortColumn`/`SortDir`/`CursorKey`
`:19,103,113`, `HistoryTally` `:562`.

### 1d. Recorder — `HistoryRecorder` **EXISTING** `history/recorder.rs:118`
`spawn`/`spawn_with` `:126,135` drain `EngineEvent`s off the fan-out and batch
them into `insert` calls; `join`/`shutdown` `:153,161` → `RecorderStats`. This is
the proxy→store path (see `repo-map.md §3b`). **NEW-PER-SPEC — Canary insert-time
matcher (§10)** attaches exactly here / at `HistoryStore::insert`: an
Aho-Corasick pass over each new blob; see `graph.md` is *not* the owner —
Canary is a token table + insert hook over this store. Contract: `(blob bytes)
→ hits recording which transmutation form matched`. Token forms precomputed;
ad-hoc chains trigger a retroactive `query`+scan over existing rows.

> **Superseded by schema v9 (PS3, see §1a):** messages are recipes of
> shared pieces now, which dedupes inside and across messages, not only
> whole identical ones. Kept for the record:
>
> **EXISTING (F1, schema v7) — content-addressed / deduped blobs (§3).** Each
> unique request/response body is stored once in `blobs`, keyed by SHA-256;
> `messages` references the hash (`store.rs store_blob`, insert path). Identical
> bodies (Recast/scanner near-identical resends) dedupe — one `blobs` row,
> refcount bumped — making `parent_id` lineage a cheap pointer; the v7 migration
> rewrites the old inline bodies once (`hexe_sha256` SQL fn). Reuses the pattern
> the findings DB's `blobs`/`evidence_blobs` pair (§2) established.

---

## 2. Findings tables (in the one engagement DB, formerly `hxfi`)

**EXISTING** `findings/store.rs`. Since F5 these tables live in the engagement
DB (`hxhi`); `FindingsStore` opens its own connection on it. Relevant to the
graph because **finding → request is one spec edge type** (`graph.md § edges`).

Schema `MIGRATIONS` `findings/store.rs`: `counters`, `findings`,
`finding_hosts`, `finding_tags`, `finding_cwes`, `evidence`, **`findings_blobs`**
(renamed from `blobs` in F5 — the lone history↔findings collision) +
**`evidence_blobs`** (content-addressed evidence bodies), `duplicate_dismissals`,
plus the shared `subsystem_schema` cursor. **For M9 pivots (F5):** `findings_host`
indexes `findings.host` (the `finding → host` edge) alongside the existing
`finding_hosts_host`; the findings↔entries join resolves on `host` (indexed both
sides).

| Symbol | Cite | Contract |
|---|---|---|
| `FindingsStore::open` / `open_in_memory` | `store.rs:478,484` | open/migrate findings DB. |
| `create(...)` | `store.rs:556` | insert a finding draft → `Finding`. |
| `get` / `get_by_seq` | `store.rs:626,636` | fetch by id / human seq. |
| `update` / `delete` | `store.rs:647,699` | mutate/remove. |
| `list(FindingsQuery)` / `count` | `store.rs:739,784` | filtered listing. |
| `tags()` / `hosts()` | `store.rs:800,806` | facet counts. |
| `add_evidence` | `store.rs:826` | attach evidence (blob dedup via `blobs`). |
| `add_evidence_from_history(finding, &HistoryStore, row, …)` | `store.rs:862` | **the finding↔transaction provenance link** — copies a `HistoryStore` row's bytes as evidence. This is today's cross-store edge; see `graph.md § findings↔request provenance`. |
| `evidence` / `get_evidence` / `blob(BlobRef)` | `store.rs:875,894,1073` | read evidence & deduped blobs. |
| `duplicates(DuplicateProbe)` | `store.rs:1096` | dedup hints. |
| Types: `FindingsQuery`/`FindingSummary`/`DuplicateProbe`/`DuplicateHint` | `store.rs:317,356,397,444` | query + result model. |

Provenance type: `Origin{kind,reference:String}`, `OriginKind{History,Recast,
Ritual,Oracle,ScanIssue,Service,Job}` `findings/model.rs:201-235` — a free-text
pointer (`"#42"`, a tab name), **not** a store-level `origin_ref`. Export/import
(V5): `findings/export.rs` — `prepare` `:218`, `render` `:288`, `export` `:316`,
`read_import` `:336`, `write` `:371`, `markdown` `:686`, `markdown_files` `:705`;
shared redaction `redact.rs` via `default_redact_headers` `export.rs:143`.

---

## 3. Assets tables (in the one engagement DB, formerly `hxas`) — hosts/services/jobs/nmap/nxc

**EXISTING** `assets/store.rs`. Since F5 these tables live in the engagement DB
(`hxhi`); `AssetStore` opens its own connection on it. The spec folds
hosts/ports/creds into graph nodes (`graph.md § nodes`), so these are the host/
service node source.

Schema `MIGRATIONS` `assets/store.rs`: `imports`, `hosts`, `host_addresses`,
`host_names`, `services`, `observations`, **`jobs`** (external-tool job records
live here, not in history), `discovered_urls`, `tls_results`, `smb_results`
(no name collides with a history or findings table, so none was renamed), plus
the shared `subsystem_schema` cursor. **For M9 pivots (F5):** `services_port`
indexes `services.port` (which hosts expose port N → `host → service` edges);
host names/addresses and `services(host,proto,port)` were already indexed; the
assets↔host join into traffic resolves on `host` (indexed both sides).

| Symbol | Cite | Contract |
|---|---|---|
| `AssetStore::open` / `open_in_memory` | `store.rs:480,486` | open/migrate assets DB. |
| `import_file(path)` | `store.rs:542` | ingest an nmap/nxc output file → `ImportOutcome`. |
| `import_spec` / `import_spec_again` | `store.rs:561,576` | re-ingest a prior import spec. |
| `import_bytes(...)` | `store.rs:587` | ingest raw bytes. |
| `import_job_output(job, cmd, bytes)` | `store.rs:601` | **nmap/nxc job stdout → hosts/services** (gnmap/XML/nxc-text parsers). The ingestion-into-assets path; see `graph.md § ingestion`. |
| `hosts` / `host` / `services` / `imports` / `observations` | `store.rs:616,622,629,635,647` | read model behind the Target tab & service actions. |
| `detect_format(bytes)` | `store.rs:777` | sniff import format. |
| Parsers (model) | `assets/mod.rs:76 parse_gnmap`; `crate::tools::parse_nmap_xml`, `parse_nxc_smb` | gnmap/XML/SMB → asset rows (`assets/mod.rs:1-64` doc). |

---

## 4. OAST store (`hxoa`)

**EXISTING** `oast/store.rs`. Schema `MIGRATIONS` `:85-110`: `payloads`,
`interactions`. Relevant to Canary (§9 cross-link) and the Oracle node.

| Symbol | Cite | Contract |
|---|---|---|
| `OastStore::open(dir)` / `open_in_memory` | `store.rs:386,392` | open the `<project>/oast/` DB. |
| `load_client`/`save_client`/`backup_client` | `store.rs:448,458,475` | persist interactsh client state. |
| `insert_interactions(...)` | `store.rs:491` | poller writes OOB hits. |
| `query(OastQuery)` / `count` / `get(OastSeq)` | `store.rs:547,586,602` | interaction views. |
| `record_payload` / `payloads` / `payload` | `store.rs:619,644,670` | registered OAST payload registry. |
| Types: `StoredInteraction`/`InteractionSummary`/`PayloadRecord`/`OastQuery`/`TimeBasis` | `store.rs:169,211,238,259,249` | interaction + query model. |

---

## 5. Config / plaintext store (git-friendly, §3)

**EXISTING** — scope, recipes, project manifest, recast tabs are plaintext/TOML/
JSON in the engagement dir (spec §3 "config → plaintext"). Notes diverge (per-row
`comment` lives in the traffic DB, §1b, not a git file).

| Symbol | Cite | Contract |
|---|---|---|
| `Manifest::parse` / `parse_with` / `to_toml` | `project/manifest.rs:271,277,367` | read/write `<project>/project.toml` (id, name, timestamps). |
| `Manifest::new` | `project/manifest.rs:258` | new manifest. |
| `ProjectId` (`random`/`as_bytes`) | `project/manifest.rs:59,63,76` | 16-byte project id. |
| `clean_name`/`salvage_id`/`now_rfc3339` | `project/manifest.rs:217,230,249` | manifest helpers. |
| `Scope::to_toml` / `from_toml` | `scope/mod.rs:529,536` | scope rules ⇄ TOML (git-diffable). Consumed by `graph.md § scope`. |
| `Scope::to_json` / `from_json` | `scope/mod.rs:573,…` | scope JSON import/export. |
| `Scope` predicates (`is_in_scope`, `request_in_scope`, `host_in_scope`, `connect_status`, `range_status`) | `scope/mod.rs:289,380,399,424,473` | the scope engine the graph & Apprentice cage read. |
| Recipe lib: `load`/`import`/`scan`/`save`/`export` | `recipe/library.rs:174,185,204,323,383` | transmutation recipes as JSON files in the repo. |
| `Recipe::from_json`/`to_json`/`validate`/`build` | `recipe/mod.rs:125,225,163,198` | recipe model (chained `Transform`s). |
| Recast tabs file I/O | `project/recast_file.rs` (`project/mod.rs` re-export) | `recast.json` bound-tab persistence (read legacy `repeater.json`). **UNVERIFIED** exact fn names. |
| Findings Markdown stash | `findings/export.rs` (§2) | findings exported as Markdown (no report generator, per MEMORY). |

> **NEW-PER-SPEC — scanner checks & payload library as plaintext (§3/§5).** Spec:
> `[check]` TOML and shareable payload/check libraries live in the engagement repo
> alongside scope/recipes. No scanner engine exists (`plugin/scanner.rs` reserved),
> so no check files. Contract: PR-able, diffable `check`/payload files loaded the
> way recipes are (`recipe/library.rs`). See `graph.md § orchestration` (checks
> fire from nodes).

> **NEW-PER-SPEC — Canary config (§10).** `[canary]` TOML entries (id, label,
> match chains, active) in the config repo; the active set compiles to the
> insert-time matcher at `HistoryStore::insert` (§1d). Contract: config file →
> indexed form set + retroactive scan trigger.

---

## 6. Cross-reference summary (storage → graph)

- `entries`/`messages` + `HistoryStore::query` are the substrate every derived
  view reads — see `graph.md § sitemap`, `§ nodes`.
- `HistoryStore::insert` (§1b) / `HistoryRecorder` (§1d) are the insert-time hook
  points for **Canary** (§10) and **reverse-enrichment** (`graph.md §
  reverse-enrichment`).
- Columns `parent_id`/`origin_ref`/`session_id` (§1a, **landed in F1 / schema
  v7**) are the **edges** `graph.md § edges` is defined over; the graph view can
  now be built over them (D0.2/M9).
- `FindingsStore::add_evidence_from_history` (§2) is today's only cross-store
  finding→transaction edge — `graph.md § findings↔request provenance`.
- `AssetStore::import_job_output` (§3) is the nmap/nxc→nodes ingestion the graph's
  host/service/cred nodes derive from — `graph.md § ingestion`, `§ orchestration`.
- `Scope` (§5) is read by `graph.md § scope` and gates `graph.md § orchestration`
  and the Apprentice cage.
