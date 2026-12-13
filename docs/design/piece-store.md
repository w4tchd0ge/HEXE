# Piece store: message bytes as recipes of shared pieces (Phase PS)

Status: PS1 to PS3 done (2026-12-07). PS4 (template refinement) is
measured and **kept** (section 12): 23 % fewer stored bytes than the PS3
layout on the synthetic corpus, no growth on the low-sharing one, search
not slower.

## 1. Problem

Schema v8 stores each request and each response as one uncompressed row in
`blobs`, keyed by the SHA-256 of the whole message. On the synthetic corpus
9922 of 9922 messages are distinct, so the dedupe never fires: one changing
header (`Date`, `Set-Cookie`, a request id) makes two otherwise equal
messages differ. Every head is copied again into the `entries_fts` trigram
index, and body search loads and scans every blob with `hexe_icontains`.

## 2. Design

A message is a **recipe**: an ordered list of references to immutable,
content-addressed **pieces**. Reassembly is concatenation, so architecture
rule 2 (raw bytes are authoritative) holds byte for byte.

- **Heads:** one piece per line, each with its line terminator; the start
  line is the first piece and the blank separator line is its own piece
  (`pieces::head`). A line longer than 8 KiB is cut into 8 KiB pieces; after
  512 head pieces the rest of the head goes to the body chunker.
- **Bodies:** content-defined chunking with a gear rolling hash
  (`pieces::chunk`, hand-written, table generated from a pinned seed). A
  changed token dirties one piece; the pieces around it still deduplicate.
- **Compression:** per piece, zstd through the `ruzstd` encoder, used
  defensively as in `jobs/blob.rs` (panic contained, decoded and compared
  before it is kept, decode capped). Skipped when the body is compressed on
  the wire or by format, when the piece is under 64 B, or when it saves
  under 10 % (`pieces::codec`). Head-line pieces are never compressed.
- **Piece id:** SHA-256 of the piece's raw bytes.

The building blocks live in `hexe_core::pieces` (`chunk`, `head`, `recipe`,
`codec`, `search`, `parallel`), with unit tests and proptests: reassembly
equals the input for arbitrary bytes; piece search equals a plain substring
search for arbitrary cuts and needles, including needles that span seams
and needles longer than a piece.

## 3. Measurements

Tool: `cargo bench -p hexe-core --bench piece_store` (own harness). It opens
a `history.sqlite` strictly read-only (`mode=ro&immutable=1`, no migration)
and reports four layouts, a piece-size sweep, reassembly time and search
time, and it fails loudly when the full scan and the piece scan disagree.
Inputs: a seeded synthetic pentest session (5000 exchanges; `--sharing low`
is the same session with little repetition), the example project (the demo
shop's 20 exchanges), and `HEXE_BENCH_DB` when set. No real traffic was
available for these numbers (`HEXE_BENCH_DB` was unset).

Machine: 16 cores, shared with other sessions during the runs (load 10 to
25), so timings are noisy; sizes and counts are exact.

### 3.1 Stored bytes, default synthetic corpus (model, MiB)

Logical traffic 131.33 MiB in 9922 messages. "avg" is the text / binary body
piece average.

| layout | heads | bodies | recipes | row overhead | total | vs current |
|---|---|---|---|---|---|---|
| 1 current (blobs) | 6.36 | 124.98 | 0.30 | 0.97 | 132.60 | 1.00x |
| 2 blobs + zstd | 4.62 | 45.44 | 0.30 | 0.97 | 51.33 | 2.58x |
| 3 pieces 256/1K | 1.29 | 8.27 | 0.20 | 1.94 | 11.71 | 11.33x |
| 3 pieces 512/2K | 1.29 | 8.97 | 0.19 | 1.56 | 12.01 | 11.04x |
| 3 pieces 1K/4K | 1.29 | 11.80 | 0.19 | 1.37 | 14.65 | 9.05x |
| 3 pieces 2K/8K | 1.29 | 14.47 | 0.18 | 1.27 | 17.21 | 7.71x |
| 3 pieces 4K/16K | 1.29 | 22.17 | 0.18 | 1.22 | 24.87 | 5.33x |
| 4 pieces+zstd 256/1K | 1.29 | 7.87 | 0.20 | 1.94 | 11.31 | 11.73x |
| 4 pieces+zstd 512/2K | 1.29 | 7.92 | 0.19 | 1.56 | 10.96 | 12.10x |
| 4 pieces+zstd 1K/4K | 1.29 | 8.34 | 0.19 | 1.37 | 11.19 | 11.86x |
| 4 pieces+zstd 2K/8K | 1.29 | 8.78 | 0.18 | 1.27 | 11.52 | 11.51x |
| 4 pieces+zstd 4K/16K | 1.29 | 10.08 | 0.18 | 1.22 | 12.77 | 10.38x |

The head copy in `entries_fts` today is another 6.36 MiB of text (plus its
trigram index); unique header lines are 1.29 MiB (4.9x fewer bytes to
index). The input file as a whole is 177 MiB, of which the message layout
is 135.8 MiB.

Pieces and sharing (default corpus):

| avg | pieces | head | body | used more than once (count) | (bytes) | dedup |
|---|---|---|---|---|---|---|
| 256/1K | 35304 | 16813 | 18491 | 27.6 % | 28.8 % | 13.73x |
| 512/2K | 28096 | 16813 | 11283 | 20.7 % | 26.7 % | 12.80x |
| 1K/4K | 24513 | 16813 | 7700 | 15.6 % | 20.9 % | 10.03x |
| 2K/8K | 22718 | 16813 | 5905 | 12.4 % | 18.1 % | 8.33x |
| 4K/16K | 21855 | 16813 | 5042 | 10.6 % | 11.7 % | 5.60x |

### 3.2 Real files and search end to end (SQLite)

Prototype piece databases written to a temporary directory and vacuumed;
"today" is today's layout rebuilt from the same rows. Search: the store's
body-search subquery run by SQLite on the input file against the piece scan
from the prototype file, 8 needles (common header token, rare token,
per-response token, 1 byte, 2 bytes, absent, 6000-byte needle from a shared
body, mixed case), median of 5 runs, page cache warm for both. Piece search
times are with 1 worker / 8 workers.

| corpus | | today | 2K/8K | 4K/16K | 8K/32K |
|---|---|---|---|---|---|
| default | file, pieces+zstd | 135.84 MiB | 12.02 MiB (11.3x) | 14.21 MiB (9.6x) | 17.24 MiB (7.9x) |
| default | search, 8 needles | 1613 ms | 475 / 296 ms | 579 / 306 ms | 712 / 313 ms |
| low sharing | file, pieces+zstd | 160.82 MiB | 50.72 MiB (3.2x) | 46.71 MiB (3.4x) | 43.20 MiB (3.7x) |
| low sharing | search, 8 needles | 1942 ms | 2065 / 849 ms | 1855 / 635 ms | 1738 / 641 ms |

Smaller sizes on the default corpus (same run series): 256/1K 11.09 MiB,
512/2K 11.16 MiB, 1K/4K 11.52 MiB. On the low-sharing corpus they are
worse: 73.1, 64.0 and 56.5 MiB, because per-row overhead and weaker zstd on
small pieces outweigh a dedup that is 1.9x at every size.

Per needle at 4K/16K, ms (SQLite full scan → pieces+zstd, 1 worker / 8):

| needle | default | low sharing |
|---|---|---|
| common header token | 37.7 → 19.2 / 20.8 | 43.0 → 25.1 / 25.9 |
| rare token | 386.8 → 109.6 / 50.7 | 451.0 → 401.5 / 130.8 |
| per-response token | 386.3 → 135.0 / 52.3 | 451.6 → 453.7 / 136.5 |
| 1 byte | 9.2 → 12.8 / 15.2 | 8.8 → 17.3 / 18.3 |
| 2 bytes | 37.1 → 19.8 / 21.4 | 41.8 → 23.5 / 25.8 |
| absent | 396.1 → 117.6 / 49.4 | 478.0 → 415.6 / 123.2 |
| 6000 bytes | 317.5 → 144.1 / 72.5 | 397.9 → 493.9 / 149.1 |
| mixed case | 42.6 → 21.0 / 23.5 | 70.1 → 24.4 / 25.5 |

Known loss: a needle found in nearly every request (the 1-byte needle)
costs 13 to 18 ms instead of 9 ms, because the piece search reads every
header-line piece once while today's `OR` stops at the request. With one
worker on the low-sharing corpus the 6000-byte needle is also slower
(494 ms against 398 ms); with more than one worker it is not.

Example project (20 exchanges, 19 KiB): 21.5 KiB → 13.1 KiB (1.6x) at 2K
and above; every search is under 2 ms in both layouts.

The first prototype (one thread, every piece decoded per search, seam
windows refetched) was 2.6 to 4 times slower than the full scan on the
low-sharing corpus. The search path in section 6 is what removed that.

### 3.3 Other timings (default corpus, 131 MiB, 5000 exchanges)

| | ms |
|---|---|
| reassemble every message, today | 10 |
| reassemble every message, pieces+zstd 4K/16K | 496 |
| cut + hash every message, 4K/16K | 570 |
| pack every distinct piece, 4K/16K | 547 (low-sharing corpus: 1945) |

Cutting, hashing and packing are 0.22 ms per exchange on the default corpus
and 0.53 ms on the low-sharing one. This is the main risk for PS3's ingest
budget (section 9).

### 3.4 Dirty pieces

A dirty piece is a body piece referenced exactly once whose two immediate
neighbours in its recipe are both shared pieces. Share of stored body bytes
(pieces+zstd), default corpus: 256/1K 9.3 %, 512/2K 16.4 %, 1K/4K 25.6 %,
2K/8K 34.7 %, **4K/16K 44.4 %**, 8K/32K 19.0 %. Low-sharing corpus at
4K/16K: 4.6 %.

## 4. Choices

- **Piece sizes: text bodies 4 KiB average, binary bodies 16 KiB average**
  (min = avg/4, max = avg*4). It is the smallest size at which piece search
  is not slower than the full scan on both corpora even with one worker,
  it is 9.6x smaller on the default corpus and 3.4x on the low-sharing one,
  and it makes the fewest piece rows of the candidates that pass (cheaper
  ingest). 2K/8K is 15 % smaller on the default corpus but 9 % larger and,
  with one worker, slower than today on the low-sharing one. The sizes are
  not an on-disk format: a recipe names its pieces, so they can change later
  without a migration.
- **Compression rules:** as in section 2 (wire-compressed or compressed by
  format: never; under 64 B: never; under 10 % gain: never).
- **Thresholds for PS3:** pieces+zstd is 9.6x smaller than the current
  layout on the synthetic corpus (required: 2x). Piece search is 2.8x (one
  worker) to 5.3x (eight workers) faster than the full scan over the needle
  set on the synthetic corpus, and not slower on the low-sharing variant
  (required: not slower). PS3 is built.
- **PS4 gate:** dirty pieces hold 44.4 % of stored body bytes on the
  synthetic corpus at the chosen size (limit 20 %), so PS4 is attempted
  after PS3 and kept only if it saves at least another 15 %. It saved
  23.1 % (model) and 27.7 % (prototype file): kept (section 12).
- **WebSocket tables stay as they are.** The corpus has no WebSocket
  traffic, so there is no measurement to justify moving them.

## 5. Schema (history schema v9)

```sql
-- One row per distinct header line (never compressed).
CREATE TABLE head_pieces (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    hash     BLOB    NOT NULL,          -- SHA-256 of bytes
    refcount INTEGER NOT NULL,
    bytes    BLOB    NOT NULL
);
CREATE INDEX head_pieces_hash ON head_pieces(substr(hash, 1, 8));

-- One row per distinct body piece.
CREATE TABLE pieces (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    hash     BLOB    NOT NULL,          -- SHA-256 of the raw (decoded) bytes
    codec    INTEGER NOT NULL,          -- 0 raw, 1 zstd, 2 raw and not packed yet
    len      INTEGER NOT NULL,          -- raw length
    refcount INTEGER NOT NULL,
    bytes    BLOB    NOT NULL           -- stored (maybe packed) bytes
);
CREATE INDEX pieces_hash ON pieces(substr(hash, 1, 8));
-- The packer's to-do list (deferred packing, below).
CREATE INDEX pieces_pending ON pieces(id) WHERE codec = 2;

CREATE TABLE messages (
    id          INTEGER PRIMARY KEY REFERENCES entries(id) ON DELETE CASCADE,
    req_recipe  BLOB NOT NULL,
    resp_recipe BLOB
);

-- Trigram index over unique header lines; rowid = head_pieces.id.
CREATE VIRTUAL TABLE head_fts USING fts5(
    line, tokenize = 'trigram', content = '', contentless_delete = 1);
-- URL and host stay per entry (small), without the heads column.
CREATE VIRTUAL TABLE entries_fts USING fts5(url, host, tokenize = 'trigram');
```

- **Deferred packing (PS3).** An insert never compresses: packing a piece
  costs more than everything else an insert does (section 10.1). A new body
  piece is stored as it came, with `codec` 0 when the rules exclude it
  already (compressed on the wire or by format, under the minimum length)
  and 2 (*pending*) otherwise. The rows with `codec = 2` are the to-do
  list; the partial index finds them, so the list survives a quit or a
  crash and costs nothing when empty. A background packer owned by the
  store (one job at most, started by a write that left pending pieces and
  at open when a previous run left some) reads a batch (at most 128 pieces,
  about 2 MiB) on the read connection, packs it holding no lock, and writes
  it back in one short transaction:
  `UPDATE pieces SET codec = 1, bytes = ? WHERE id = ? AND codec = 2`, or
  `codec = 0` when zstd saves under 10 % or the piece cannot be packed, so
  no piece is tried twice. It waits out a burst of writes (20 ms after the
  last one), stops with the store's last handle, and never touches ids,
  hashes, lengths or reference counts; a piece collected meanwhile is not
  there to update. Readers take `codec` and `bytes` from one row and read
  2 exactly like 0. `HistoryStore::pack_pending` drains the list in the
  caller's time (shutdown, benchmarks, tests);
  `HistoryStore::set_background_packing` switches the background job.
- Head lines live in their own table so the head pass of a search reads a
  compact table and never touches body rows.
- The hash index covers the first 8 bytes only (an expression index); a
  lookup compares the full hash. This saves about 30 B per piece against a
  unique index on the whole hash.
- Ids are `AUTOINCREMENT`: a piece id is never reused after garbage
  collection, so a cached search result can never name a different piece.
- `blobs` and the `messages.req_hash/resp_hash` columns and indexes go.
  The whole-message SHA-256 is not stored (it would cost 64 B per row and a
  second hash pass at ingest); the migration checks it once (section 8).

## 6. Recipe encoding

`recipe = varint(head_count) ++ ids(head piece ids) ++ ids(body piece ids)`

`ids` is `pieces::encode_ids`: LEB128 varints, a run of consecutive ids
folded into `(first << 1 | 1, run - 2)`, a single id as `first << 1`.
Pieces of a new message get consecutive ids, so a fresh body is two
varints. Decoding caps the piece count before allocating; a damaged recipe
is an error for that row, never a panic.

## 7. Search

Results are exactly those of a full scan with `find_ci` (ASCII
case-insensitive byte substring) over the whole message.

**Seam check.** With needle length `n` and `k = n - 1`, a match that lies in
no single piece crosses a seam. For each piece the scan keeps, besides
"contains the needle", which needle prefixes end at the piece's last bytes,
which needle suffixes start at its first bytes, and (for pieces shorter than
the needle) which needle offsets the whole piece matches: three 64-bit
masks. Walking a recipe left to right, a set of "needle positions reached"
is carried across each seam by mask operations, so a match spanning two or
more adjacent pieces is found without fetching any piece again, and every
distinct piece is scanned once for the whole corpus.

**Long needles.** A needle over 64 B is searched by a 64 B slice of itself
(a necessary condition) through the same path; only the candidate recipes
are reassembled and checked against the whole needle.

**Two passes.** Pass 1 scans head-line pieces and decides every row whose
request or response head already matches (today's `OR` short-circuit). Pass
2 scans body pieces only if undecided rows remain, and only the body pieces
those rows reference.

**Parallel.** Unpacking and scanning pieces runs on scoped worker threads
(`available_parallelism`, at most 8) in 8 MiB batches; the walk over the
recipes is single-threaded. The byte scan uses `aho-corasick` (already a
dependency) with ASCII case-insensitivity, proptested equal to `find_ci`
(413 → 1089–1344 MiB/s on one thread).

**In the store.** A text filter runs a prepass on the blocking thread
before its SQL: it builds the set of matching entry ids and the SQL tests
`hexe_text_hit(token, e.id)` against it. Head hits for needles of three or
more characters without a line break come from `head_fts` (the same trigram
semantics as today, per line); shorter needles and needles with a line
break scan the head-line pieces. `url` and `host` are matched in
`entries_fts` as today. The hit set is kept per needle and search mode and
extended after writes (new rows evaluated, rows changed in place evaluated
again). Head-only search finds the rows naming a matching line through the
head map (`history/headmap.rs`, PS3 fix round): row id → header-line piece
ids in memory, about 16 B a row plus 4 B a line, built on the first
head-only search and kept up to date the same way; past its caps (2 M rows,
16 M line ids, 1 M odd lines) or with piece ids past 32 bits, the rows'
recipes are walked instead (§10.2).

Memory: about 40 B plus the key per distinct piece, capped at 2 M pieces;
beyond the cap pieces are rescanned on demand (slower, still correct).

## 8. Migration (v8 → v9)

1. Before anything changes, the file is copied to
   `<name>.pre-pieces` beside it (`VACUUM INTO` a temporary file, 0600,
   renamed into place; every attempt writes a fresh copy, replacing one an
   earlier attempt left, QA-2930). No copy, no migration: the open fails
   with the reason and the file is untouched. In-memory databases skip the
   copy. On unix the path reaches SQLite as bytes, so a project folder
   whose name is not UTF-8 works.
   Every error from here to the commit is a `MigrationFailure` (a SQLite
   error, a damaged value of the old layout: `Step`), never a damaged file:
   the app keeps history in memory and never sets the file aside for it
   (QA-PS3-1). `MigrationFailure::cause` says disk full / not permitted /
   N rows mismatched for the warning.
2. One immediate transaction, as for every earlier migration: create the
   new tables; for every `blobs` row cut the message, store its pieces and
   write the recipes of the messages that use it; rebuild `head_fts` and
   `entries_fts`.
3. Still inside the transaction, every message is reassembled from its
   pieces and its SHA-256 compared with the old `blobs.hash`. One mismatch
   aborts the migration: the transaction rolls back and the open fails.
4. Drop `blobs` and the old `messages`, set `user_version = 9`, commit.
   The rewrite stores pieces as an insert does; the pending ones are then
   packed inside the same transaction, on worker threads, before the
   check, so a migrated file has nothing pending.
5. After the commit, `VACUUM` gives the freed pages back (best effort: a
   failure leaves a valid, larger file). `auto_vacuum = INCREMENTAL` is set
   before it, so the migrated file, like every new file, is laid out for
   the packer's `incremental_vacuum` after it drains (256 pages a step, a
   short hold of the writer each, stopping when a write comes in; then a
   passive checkpoint; the WAL is cut back to 8 MiB when it restarts).

   A run stopped during this compaction (killed, power lost) leaves a
   valid v9 file that still holds the old layout's free pages and is not
   laid out for incremental vacuuming; the next open sees more than a
   quarter of the pages free (and over 8 MiB) and finishes the compaction
   then, on the open's thread, saying "Compacting history (one time)"
   (QA-PS3-4). A file that *is* laid out for it and opens with that much
   free space, and any file after a delete or a clear, hands the pages
   back in the background through the packer's job (QA-PS3-5).
6. **The proxy starts after the upgrade** (QA-PS3-6, kept on purpose): the
   engine opens the history before it starts the proxy, so while a file is
   upgraded (seconds per 100 MB: 251 MB took about 4.5 s in the real-app
   test) the proxy port refuses connections; requests sent after the
   upgrade are recorded normally. Recording into a history that is being
   rewritten in one transaction would need a second store or a queue of
   unbounded size, and a failed upgrade would then have to drop or move
   what was captured meanwhile. The toasts say an upgrade is running.

Progress (rows done of rows total, then "verifying", then "compacting") is
reported through a callback that the engine turns into `EngineNotice`s. An
older hexe refuses a v9 file as too new. The copy holds the same traffic as
the file; the user deletes it when satisfied.

## 9. Store behaviour that must not change (PS3)

`get`, head and capped reads (`exchanges`, `request_heads`),
`newest_response_for_url`, `complete` (pending rows), `delete` and `clear`
with piece refcounts and garbage collection, `for_each_message`,
`for_each_message_with_target` (the scanner's passive history walk, added on
`main` by SC2 while this line was off it and moved from whole-message values
to recipes at the merge: each message is put together from as many pieces as
the walk's cap needs, pages of 200 rows or 8 MiB as before), the
`InsertObserver` hook (raw bytes in hand, after commit, outside the lock),
byte-range evidence spans, head search and body search keep their public
API and results.

Ingest budget: `cargo bench -p hexe-core --bench ingest` must stay within
25 % of main. Results: see section 10 (filled in by PS3).

## 10. PS3 results

### 10.1 Ingest (PS3 part A, 2026-12-07)

`cargo bench -p hexe-core --bench ingest`, median ns per exchange. The
machine was shared with other builds (load average 8 to 9 on 16 cores), so
the binary of the branch before PS3 and the PS3 binary were run alternately,
three rounds of `--runs 3` each; the table gives the three medians of each.

| case | before PS3 | PS3 | change, round by round |
|---|---|---|---|
| `single` | 370,542 / 304,681 / 346,762 | 369,912 / 326,702 / 332,291 | 0 % / +7 % / -4 % (within the 25 % budget) |
| `batch256` | 164,024 / 146,596 / 161,954 | 108,180 / 105,674 / 112,231 | -34 % / -28 % / -31 % |

**The timed loop excludes packing.** An insert stores body pieces as they
came; the packer runs behind it (section 5). The bench switches the
background packer off and, after each case, times `pack_pending` over what
the case left: `single` (2,200 exchanges, 3,160 pieces packed) drains in
157 to 190 ms, 71 to 87 µs per exchange; `batch256` (10,752 exchanges,
15,172 pieces) in 844 to 935 ms, 79 to 87 µs per exchange, on worker
threads. In the app that work runs on a blocking thread between bursts.

How it got there. With packing inside the insert, the first PS3 build
measured `single` +67 % and `batch256` +11 % (packing before the lock, on
worker threads for a batch). Stage timers over one run (12,952 exchanges,
every message unique, as the bench generates them) put packing at 155 µs
per exchange and everything else the piece store adds (cutting, hashing,
look-ups, piece and index rows, reference counts) at about 50 µs. Packing
is the `ruzstd` encoder plus the decode that checks its frame: 34 µs for a
1 KiB piece, 73 µs for 2 KiB, 116 µs for 4 KiB. A 4 KiB response alone cost
more than the budget's headroom, so packing left the insert (decision
2026-12-07). What stays in the insert: cutting and hashing before the write
lock (worker threads for a batch), a writer-side memory of piece row ids,
one reference-count write per piece and transaction. `batch256` is faster
than before PS3 because the per-row trigram index of the heads is gone:
only header lines never seen before are indexed.

Durability is unchanged: one transaction per insert, as before; a piece
that is never packed is merely larger.

### 10.2 The real store: migration, search, sizes (PS3 part B, 2026-12-07)

Measured with `cargo bench -p hexe-core --bench real_store` (`benches/real_store.rs`)
on the synthetic session of the tool (5,000 exchanges, seed `DEFAULT_SEED`), default
and `--sharing low`. The v8 files were written by the store of the commit before PS3
(`f8c90c96`), built in a scratch copy with the same bench file (its `write` and
`search` use only API that commit has; the v9-only part stubbed), and the v8
searches were timed with that build. Machine: 16 cores, shared with other builds;
the load average is given per run. Every figure is a median of 3 runs; search runs
open the store anew each time (no kept hit set), with a warm page cache.

**Migration** (`migrate`, a fresh copy of the v8 file each run, sizes in MB = 10^6
bytes):

| corpus | v8 file | v9 file (after `VACUUM`) | backup | time (runs) | load |
|---|---|---|---|---|---|
| default | 185.6 MB | 23.9 MB (7.8x smaller) | 183.9 MB | 5.5 s (4.0 / 5.5 / 6.0) | 12 |
| low sharing | 212.5 MB | 59.5 MB (3.6x smaller) | 210.1 MB | 7.9 s (8.2 / 7.9 / 7.1) | 13 to 15 |

Phases, default corpus, run 1: backup 0.7 s, rewrite 1.1 s, packing 0.25 s, verify
1.1 s, compaction 0.2 s. The backup is the old file as `VACUUM INTO` writes it, so
it is about as large as the file was; the user may delete it once the project looks
right. The app shows the migration as toasts (decision "Piece store, upgrade
notices").

**Search** (`HistoryStore::query`, all matches; the same rows on both sides, checked
by an id checksum for every needle, body and head, all and one page). Two rounds,
each running the two builds back to back:

| corpus, search | v8 (round 1 / 2) | v9 (round 1 / 2) | v9 vs v8 |
|---|---|---|---|
| default, bodies, 8 needles | 1,822 / 3,404 ms | 521 / 932 ms | 3.5x / 3.7x faster |
| low sharing, bodies | 2,075 / 4,042 ms | 1,086 / 2,179 ms | 1.9x faster |
| default, heads only | 86 / 147 ms | 174 / 289 ms | 2.0x slower |
| low sharing, heads only | 78 / 161 ms | 189 / 358 ms | 2.2x to 2.4x slower |

Load: round 1 v8 7, v9 16; round 2 v8 18 to 22, v9 15 to 20. Per needle, default
corpus, round 1, bodies (v8 → v9): common header token 66 → 71 ms, rare token
389 → 92, per-response token 430 → 69, 1 byte 34 → 26, 2 bytes 68 → 29, absent
433 → 53, long (6,000 bytes from a shared body) 326 → 119, mixed case 75 → 63. A
needle every row holds answers on the heads in both; a needle few rows hold is
where v8 read every blob and v9 reads each distinct piece once. On the
low-sharing corpus needles held by nearly every head cost more in v9 (common header
token 73 → 187 ms): the rows the heads leave undecided still send the scan through
the body pieces.

**Head-only search: the walk, then the head map (fix round).** At first v8 looked
a needle up in a per-row trigram index and had the row ids at once (rare token
0.7 ms), while v9 looked it up in `head_fts` (head lines, not rows) and then
walked every row's recipes to find the rows naming a matching line: about 2 µs
a row, 10 to 15 ms at 5,000 rows whatever the needle. The fix round
(decision "PS3 review decisions" (2)) keeps a head map in memory
(`history/headmap.rs`: row id → header-line ids, about 16 B a row plus 4 B a
line, capped, built on the first head-only search and then extended by id like
the kept hit sets). Re-measured the same way on the same v8 files and
synthetic sessions (median of 3, 8 needles; "cold": every query on a store
opened afresh, so each one builds the map; "warm": `--warm`, one head-only
query first, as a session that has searched once):

| corpus, search | v8 | v9 before the map | v9 cold | v9 warm |
|---|---|---|---|---|
| default, heads, all matches | 71.9 ms | 149.9 ms | 136.8 ms | 69.7 ms |
| default, heads, one page | 37.6 ms | 117.0 ms | 103.2 ms | 37.5 ms |
| low sharing, heads, all | 66.8 ms | 154.4 ms | 150.0 ms | 78.3 ms |
| low sharing, heads, one page | 33.3 ms | 121.5 ms | 115.4 ms | 45.1 ms |
| default, bodies, all | 1,761 ms | 397 ms | 378 ms | 366 ms |
| low sharing, bodies, all | 1,978 ms | 784 ms | 784 ms | 776 ms |

Load: v8 3.5, v9 before 3.7 to 3.8, v9 with the map 6.3 to 6.9 (2026-12-07).
**Head-only search is at v8's time once the map is built on the default
corpus, and 17 % (all) to 35 % (page) slower on the low-sharing one; the
target "≤ v8" is met on the first and missed on the second.** Per needle, warm
(low sharing, v8 → v9): common header token 13.7 → 11.0 ms, 1 byte 16.6 →
15.7, 2 bytes 20.4 → 18.6, mixed case 13.2 → 12.4, rare token 0.9 → 2.8,
absent 0.3 → 0.7, and the 6,000-byte needle 0.9 → 15.9 ms: every needle a
line holds is now faster than v8, the floor is 0.6 to 2.8 ms, and the whole
gap is the long needle, which no index answers in v9 (it is matched by
scanning every head line, since it may span lines). The first head-only search
of a session pays for the map: the cold column is the warm one plus a build
per query, about 8 ms at 5,000 rows ((136.8 − 69.7) / 8 needles), so roughly
0.2 s at 100,000 rows, once. Body search is unchanged by the map.

**A capture burst before and after packing** (`burst`: the session inserted in
batches of 256 with the packer held back, then `pack_pending`; file plus WAL;
"before": the PS3 tip before the fix round, load 4.2; "after": with
`auto_vacuum = INCREMENTAL` and the reclaim, load 6.9):

| corpus | after the burst | after `pack_pending` (before → after) | checkpointed (before → after) | after `VACUUM` | pack time (before → after) |
|---|---|---|---|---|---|
| default | 45.1 MB (4,591 pending pieces) | 45.2 → 35.0 MB | 36.7 → 26.6 MB | 24.0 MB | 0.26 → 0.36 s |
| low sharing | 124 to 129 MB (17,739 pending) | 128.6 → 83.8 MB | 115.7 → 75.4 MB | 59.6 MB | 2.52 → 1.36 s |

Before, packing made about half the pages free but did not shrink the file
(SQLite kept the free pages for the next inserts). Now new and migrated files
are laid out for incremental vacuuming, and once the packer drains it hands the
free pages back in 64-page steps (each a short hold of the writer, yielding to
new writes in the background pass), with a passive checkpoint every 16 steps
and at the end; the WAL is cut back to 8 MiB when it starts over. What is
left over a `VACUUM` is the fragmentation of the moved pages. The v8 file of
the same session is 185.6 / 212.5 MB. Inserts took 1.1 s (default) and 2.0 s
(low sharing) for the 5,000 exchanges. Migration with the fix round: 3.1 s
(default, 185.6 → 23.9 MB) and 4.7 s (low sharing, 212.5 → 59.6 MB), load 7.

## 11. Running the tool on a project file

```sh
HEXE_BENCH_DB=/path/to/project/history.sqlite \
  cargo bench -p hexe-core --bench piece_store
```

or `cargo bench -p hexe-core --bench piece_store -- --db /path/to/history.sqlite`.
The file is opened read-only and nothing is copied from it; the output holds
only counts, sizes and timings. Close hexe first: rows that are only in the
write-ahead log are not measured (the tool says so).

## 12. PS4: template refinement (kept)

### 12.1 The rule (`pieces::template`, shared by the store and the tool)

- **Endpoint:** method + host (lower case) + path without query or
  fragment, from the request (`endpoint_key`; the authority of an
  absolute-form target, else the `Host` header).
- **Template:** the endpoint's previous response with a body, in insert
  order, as it was stored (its refined recipe). Requests are not refined:
  measured with requests too, the bytes were identical on both corpora
  (request bodies here are small and differ throughout), at twice the map.
- **Region:** a maximal run of body pieces of the plain cut that are not
  stored yet.
- **Same position (`locate`):** the region is anchored on the stored
  piece before it (or the body start) and the stored piece after it (or
  the body end). The template region runs from the end of the left
  anchor's first occurrence in the template's body to the start of the
  right anchor's first occurrence after that; an anchor the template does
  not hold falls back to the same body offset (left) or the same length
  (right).
- **Split (`split`):** `p` = common prefix of region and template region,
  `s` = common suffix of the rest. The template's pieces lying wholly in
  the prefix (from its start) and wholly in the suffix (from its end) are
  cut again exactly, so they deduplicate by hash; the leftover of the
  prefix or suffix becomes one piece when it is at least `MIN_SPLIT` =
  256 B, else it joins the middle; the middle keeps the plain cut's
  boundaries inside it. A region whose split equals the plain cut is left
  alone. Every range is stored as an ordinary content-addressed piece, so
  reassembly, search, packing and reference counts are unchanged.

### 12.2 Measurement and baseline

Baseline ("the PS3 layout"): layout 4, pieces + zstd at the PS3 sizes
(4K/16K), every distinct piece packed by the codec rules, in the same run
of the tool. Totals are the tool's size model (heads + bodies + recipes +
per-row overhead, section 3) and, as the deciding real number, the
prototype file after `VACUUM`. Since PS4 the prototype's piece tables carry
the store's hash key, reference count and hash index, so the file holds
the real per-row cost: 186 B per piece row on the default corpus and 275 B on the low-sharing one (file bytes beyond payload
and recipes, over pieces), against 56 B in the model. Search equality is
asserted for every needle in memory and from the prototype file.
Synthetic corpora only (`HEXE_BENCH_DB` unset), 2026-12-07, load 4 to 10.

| corpus | PS3 model | template model | PS3 file | template file | pieces |
|---|---|---|---|---|---|
| default | 12.77 MiB | 9.82 MiB (−23.1 %) | 15.43 MiB | 11.16 MiB (−27.7 %) | 21,855 → 22,028 |
| low sharing | 40.39 MiB | 40.10 MiB (−0.7 %) | 48.84 MiB | 48.39 MiB (−0.9 %) | 40,581 → 40,747 |
| example project | 13.1 KiB | 13.0 KiB (−1.1 %) | 40.0 KiB | 40.0 KiB | 85 → 86 |

(template = minimum split 256 B.) Dirty bytes (section 3.4) fall from
44.4 % to 23.7 % of stored body bytes on the default corpus.

**Minimum split sweep** (default / low-sharing model totals): 32 B 9.82 /
40.09 MiB; 64, 128 and 256 B 9.82 / 40.09–40.10 MiB; 512 B 9.90 / 40.18 MiB;
1024 B 10.06 / 40.22 MiB. 64 to 256 B are the same within 0.1 %; 256 B is
kept because it makes the fewest tiny pieces (a piece row costs about
190 to 280 B in the file).

**Cost** (default corpus): 2,122 of 9,922 messages refined; 3,005 regions,
2,123 cut differently; 3,319 template pieces reused (9.75 MiB), 495
leftover pieces (1.43 MiB), 1.57 MiB of differing middles; 17.7 MiB of
template bytes compared (read back). Cutting with refinement 590 ms
against 570 ms plain, the refinement step 36 ms (about 17 µs per refined
message). Endpoint map: 520 endpoints, 47 KiB (64 B an endpoint + 12 B a
piece); keeping the last bodies themselves would take 5 MiB on the default
and 71 MiB on the low-sharing corpus, which is why the store reads the
template back from its pieces instead.

**Search (tool)**, 8 needles, pieces + zstd: in memory 125.7 → 94 ms; from
the prototype file 555 → 375 ms (1 worker) and 291 → 254 ms (8 workers).
Low sharing: 287 → 291 ms, 1721 → 1731 ms and 553 → 559 ms (within the
run-to-run noise of the shared machine). Reassembly unchanged (481 → 484
ms; low 575 → 576 ms).

### 12.3 The store

`PieceTx::store_planned(message, plan, endpoint)`: a response passes its
request's endpoint (insert, `complete`, and the v8 → v9 migration, which
walks rows in id order). Only when the endpoint has a template is a new
body piece looked at as part of a region: the pieces after it are looked
up without counting a reference until the next stored one (the right
anchor), the template region is read back from its pieces (at most
256 KiB; a piece gone, damaged or not its remembered length means no
refinement, never an error), split, and every part stored as usual
(known by hash, or inserted raw/pending for the packer). Per message
(QA-PS4-1) each template piece is read and decoded at most once, and the
template bytes read plus copied out stay within twice the body plus
128 KiB, at most 8 MiB; past the budget, or after a piece that cannot be
read back, the rest of the message is cut plainly. A hostile body of
repeated `A U_i B` triples (4 MiB, every region anchored ~240 KiB apart
in the template) read about 100 MB of the template before, 8.26 MB now.
A body the codec rules call compressed (declared `Content-Encoding` or
its magic bytes) is not refined: it differs throughout after its first
change. The transaction's own template map holds at most 4,096 endpoints
(more are not learned in that transaction). The response
with a body then becomes the endpoint's template; one without (a 304, a
redirect) keeps the old one.

The **template map** lives with the writer's piece cache: endpoint →
the body pieces `(row id, length)` of its last response, at most 4,096
endpoints, 256 pieces a response and 64 Ki pieces in all (16 B each, about
1 MiB at most); a full map is emptied. It starts empty at open (no
rebuild: it refills from the next responses), learns only from committed
transactions, and is emptied with the cache when a transaction fails or
history is cleared. Schema, recipe encoding, deferred packing, reference
counts and every byte reader are unchanged.

**Real store** (`benches/real_store`, PS3 tip `2163613c` against PS4,
built alternately from the same tree, load 4 to 5):

| | PS3 | PS4 |
|---|---|---|
| burst, default: inserts / file after `pack_pending` + checkpoint / after `VACUUM` | 1,176 ms / 26.6 MB / 24.0 MB | 1,140 ms / 20.6 MB / 19.4 MB (−19 %) |
| burst, low sharing | 2,251 ms / 75.4 MB / 59.7 MB | 1,976 ms / 74.5 MB / 59.1 MB (−1 %) |
| search, default, bodies, 8 needles, all / page (2 rounds) | 352, 350 / 319, 318 ms | 303, 308 / 271, 273 ms |
| search, low sharing, bodies | 702, 705 / 669, 671 ms | 695, 688 / 656, 659 ms |
| search, heads only (both corpora) | 137–152 ms | 136–152 ms |

Every search returned the same rows (id checksums equal for all 32 cases
per corpus). **Ingest** (`benches/ingest`, `--runs 3`, three rounds each,
alternating; median ns per exchange): `single` PS3 314,161 / 273,131 /
317,672, PS4 279,902 / 314,572 / 306,512 (−4 % to +15 % round by round,
median of medians −3 %); `batch256` PS3 101,897 / 103,370 / 104,239, PS4
101,836 / 110,161 / 107,248 (0 to +7 %). The ingest bench gives every
exchange its own path, so it measures the map's upkeep, not refinement;
the refine path is in the burst above (inserts not slower). Both stay well
inside the 25 % budget against main (section 10.1: PS3 was within 7 % of
the code before it, `batch256` 30 % faster).

**Migration** (`real_store migrate`, the same v8 files as section 10.2,
written again by the store of `f8c90c96`; PS4 with the per-message read
budget, 3 runs, median; load 1.9 to 2.2, against 12 to 15 in section
10.2, so the times are not a like-for-like comparison):

| corpus | v9 file (after `VACUUM`) | time (runs) | rewrite (rows) phase |
|---|---|---|---|
| default | 19.3 MB (PS3 23.9 MB, −19 %) | 3.1 s (2.94 / 3.11 / 3.13) | 0.94 s (PS3 1.1 s) |
| low sharing | 59.0 MB (PS3 59.5 MB) | 4.5 s (4.52 / 4.51 / 4.46) | 1.25 s |

Phases, default, run 1: backup 0.3 s, rewrite 0.94 s, packing 0.11 s,
verify 1.04 s, compaction 0.15 s. Refinement adds no visible time to the
rewrite. The hostile body of QA-PS4-1 (release): 18 ms refined against
18 ms at another endpoint (before the budget: 221 against 21 ms).
