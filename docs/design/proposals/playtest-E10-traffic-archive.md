# Proposal E10: "cache" a project's traffic, also after X requests

Status: approved 2026-12-13 (user: all as recommended). Playtest item E10, tied to A6 (`docs/playtest-2026-12.md`).
Written against local `main` at `9c8ea63c0`, which now has the piece store
(`docs/design/piece-store.md`).

## 1. The ask

> "There should be an option to 'cache' the current project's traffic maybe?
> With an option to do this automatically after X requests."

## 2. What "cache" could mean

| # | Reading | Fits "automatically after X requests"? |
|---|---|---|
| R1 | **Archive:** move older traffic out of the way so the project stays small and fast, but keep it | yes |
| R2 | **Compact now:** pack and shrink the file on demand | partly (a size trigger) |
| R3 | **Snapshot:** save a copy of the project at this point | yes, but that is a backup |
| R4 | **Serve from cache:** answer the browser from stored responses | no |

The ask came with A6 (file size, storage). R1 is the likely meaning and is designed below; R2 is its
cheap first step. R3 and R4 are not proposed.

## 3. Today

- One `history.sqlite` holds every row; message bytes are recipes of shared, zstd-packed pieces (schema
  v9) with a background packer and incremental vacuum (`crates/hexe-core/src/history/piecestore.rs`).
- Search: `entries_fts` (URL, host) and `head_fts` (unique header lines), both trigram; bodies are
  scanned piece by piece.
- `HistoryStore::delete` and `clear` exist (`history/store.rs:965-974`). There is no archive, no age
  or count limit, and no "compact now" action.
- The A6 triage measured two QA files on v8: in the 41,483-row one bodies were 0.95 MB and index text
  9.3 MB of 89 MB. **The index, not the bodies, dominated.** No real project has been measured.

## 4. Decisions this touches

- F5: "there is **one engagement DB file**". **This proposal asks for an exception:** read-only
  archive segment files beside it. The hot file stays the one place that is written.
- F1/M9: lineage (`parent_id`), `origin_ref`, `session_id` are columns on history rows; the graph
  "is an on-demand pure view" over the store.
- Findings: evidence is **pinned** (bytes copied into the findings tables), so a finding does not
  depend on its history row staying hot.
- Canary: "hits are a derived view over the store, never written out".
- Entity world: rebuilt from store rows; "entities derived only from deleted rows disappear on
  rebuild" (`docs/arch/entity-graph-ecs.md`).

## 5. Measure first

On the user's real project, closed, read-only (the tool of piece-store.md §11 plus SQLite `dbstat`):

1. File size split: entries, recipes, pieces, `head_fts`, `entries_fts`, other indexes, free pages.
   Before and after the v9 upgrade and a full vacuum.
2. Row count, and rows per day of work.
3. Timings at that size: open the project, scroll Traffic, a head search, a body search, open an
   exchange, world rebuild, canary sweep.

If after v9 the file is small and the timings are flat, **phase 0 below is the whole answer** and
the archive is not built.

## 6. Proposed design

### 6.1 Phase 0: see it and compact it (R2)

- Settings › Project › Storage shows the split from section 5 and the backup files (`*.pre-pieces`,
  `*.pre-f5`) with their sizes.
- `history.compact_now`: drain the packer, then vacuum, off the UI thread, with progress in Jobs.
  `history.delete_upgrade_backups` with a confirm.

### 6.2 Archive segments (R1)

- A segment is a read-only SQLite file `<project>/archive/seg-0001.sqlite` (0600; own `application_id`
  tag, proposed `hxar`) holding a contiguous id range: entries with all columns, recipes and the pieces
  they need, fully packed. **No FTS tables**, only the id and time indexes.
- **Ids never change.** A row keeps its `HistoryId` and `uuid`. The hot file keeps a small table
  `archive_segments(seq, first_id, last_id, rows, bytes, first_time, last_time, sha256)`. A lookup
  by id that misses the hot file is answered from the segment whose range holds it.
- **Writing a segment** (owner process, background, cancellable): copy rows up to the cut into a
  temporary file, verify (row count; every message re-assembled and hashed against the hot copy),
  fsync, rename, record it, then delete the rows from the hot file in batches and vacuum. A crash
  before the rename leaves the hot file untouched; after it, the delete finishes at the next open.
- **What stays hot whatever its age** (pinned): rows with a comment or highlight, rows a Recast tab
  or group was made from, rows named by an open scan task, and rows still held or pending.

### 6.3 What points at archived rows

| Pointer | Behaviour |
|---|---|
| Lineage `parent_id` | resolves by id through the segment table; the graph shows the parent with an `archived` chip |
| Findings evidence | unaffected (pinned bytes); "open source request" opens the archived row |
| Scan issues, `HitRecord.txns` | resolve by id; evidence spans work (bytes are identical) |
| Canary hits | the sweep at open and after adding a form walks segments too (slower); hit rows show the chip |
| Map / entity world | the rebuild reads segments' entry rows (heads only), so hosts and endpoints do not vanish; counts include archived rows |
| Send to Recast/Ritual/Comparer | works from an archived row like any other |

### 6.4 Listing and search

- Traffic shows hot rows by default and ends with one line:

```
  #41,200  GET  /static/app.js            200  88.0k  14:02
─ 41,199 older rows archived (3 segments, 212 MB) · show ─
```

- `history.toggle_archived` includes them in the list; a filter term `archived:yes|no|only` does the
  same in the filter line. Sorting and paging merge by id.
- Search in segments has no trigram index: URL/host terms scan the segment's entries, head and body
  terms scan its unique pieces (the piece store's scan path), after the hot results; the count line
  says `searching archive… 2 of 3`. An on-demand index per segment is a later option.

### 6.5 Triggers and undo

- Config: `[history] archive_after_rows = 0` (0 = off; else keep about this many newest rows hot) and
  `archive_after_days = 0`. No default chords are chosen for the actions below.
- Automatic: when hot rows exceed the limit by 10 %, archive down to the limit. Never while a Ritual
  attack or a scan is running, and not more than once per 10 minutes. A toast names what was moved.
- Manual: `history.archive_up_to_here` (on a Traffic row), `history.archive_now` (asks for a limit).
- Undo: `history.restore_segment` copies a segment's rows back into the hot file (same ids),
  rebuilds their index entries and removes the segment. `history.delete_segment` deletes the rows
  for good, after a confirm that names the row count and time span.
- `HistoryStore::clear` (clear all traffic) asks whether segments go too.

## 7. Failure modes and security

- A missing or altered segment: its rows show `archived · segment missing`; nothing is dropped silently.
- Segments hold the same sensitive bytes as the hot file: same 0600 and export exclusions.
- Disk full while writing a segment: the temporary file is removed, the hot file is untouched.
- An older HEXE refuses the project as too new (the history schema number rises), so it cannot lose
  sight of archived rows.
- Second windows (proposal C3) read segments like the owner; only the owner writes or restores them.

## 8. Out of scope

Snapshots (R3); answering requests from stored responses (R4); moving segments to another disk or
machine; archiving findings, assets or OAST data; a retention rule that deletes without asking.

## 9. Plan

| Phase | Content | Size |
|---|---|---|
| M | The measurement of section 5 on a real project | S |
| 0 | Storage view, `history.compact_now`, backup cleanup | M |
| 1 | Segment format, writer with verify, id fall-through, pins, manual archive, restore/delete | L |
| 2 | Traffic line and toggle, filter term, archive search, chips, UX spec + tree schema + tutorial checklist | L |
| 3 | Automatic thresholds, world and canary over segments | M |
| 4 | Optional on-demand segment index | M |

## 10. Decisions for the user

1. Which reading did you mean: R1 archive, R2 compact now, R3 snapshot, R4 serve from cache?
   **Recommended: R1, with R2 as its first step.**
   → decided: R1 (archive), with R2 (compact now) as its first step.
2. Measure your real project first and stop after phase 0 if it is already small and fast?
   **Recommended: yes.**
   → decided: yes, measure first and stop after phase 0 if the project is already small and fast.
3. Allow read-only segment files beside the one engagement DB (exception to F5)? **Recommended:
   yes.**
   → decided: yes (an exception to F5's one-engagement-DB rule, for read-only segment files only; the hot file stays the one place that is written).
4. Archived rows: hidden behind one line by default, or always listed? **Recommended: hidden behind
   the line.**
   → decided: hidden behind the one line.
5. Archive search with no index (slower, no extra disk), or keep an index per segment?
   **Recommended: no index; add it on demand later.**
   → decided: no index; add it on demand later.
6. Automatic archiving off by default? **Recommended: yes, off** (`archive_after_rows = 0`).
   → decided: yes, off (`archive_after_rows = 0`).
7. Do commented and highlighted rows always stay hot? **Recommended: yes.** → decided: yes.
