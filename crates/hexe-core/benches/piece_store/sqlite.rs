//! Search end to end through SQLite: what the in-memory comparison leaves
//! out on both sides.
//!
//! - **Full scan as the store runs it today** ([`sql_full_scan`]): the
//!   body-search subquery of `history/query.rs` on the read-only input
//!   connection, with a connection-local `hexe_icontains` (the same
//!   `find_ci`; registering a function writes nothing to the file). SQLite
//!   loads every blob to call it.
//! - **Piece scan from a file** ([`Prototype`]): a prototype piece
//!   database built in the scratch directory (never beside the input):
//!   `pieces(id INTEGER PRIMARY KEY, hash, codec, len, refcount, bytes)`
//!   with the store's index on the first 8 hash bytes (since PS4, so the
//!   file holds the real per-row cost) for body
//!   pieces, `head_pieces` (the same columns, one id space) for pieces
//!   first met as head lines, so the head pass reads only those, and
//!   `recipes(entry_id, side, head, ids)` with `pieces::encode_ids`
//!   (`head`: how many leading pieces are head lines). The scan is the
//!   library's
//!   two-pass row search: the head-line pieces are read, unpacked and
//!   scanned (on worker threads), every row is tried on its head lines;
//!   only if rows stay undecided are the body pieces they name read and
//!   scanned, and those rows tried whole. A long needle's candidates are
//!   reassembled piece by piece (fetched by id) and checked.
//!
//! Each side runs once untimed before it is timed.
//!
//! Both read through the operating system's page cache, which is warm in
//! both cases (the files were just read or written); SQLite's own page
//! cache is its default size.
//!
//! File sizes are real: the prototype's size on disk after `VACUUM`, the
//! input's `page_count * page_size`, and a prototype of today's layout
//! (`blobs` + `messages` with their indexes) built from the same rows, so
//! the three compare like with like (the input file also holds the
//! `entries` table, the head index and every other index).

use std::borrow::Cow;
use std::cell::Cell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rusqlite::functions::FunctionFlags;
use rusqlite::{params, Connection};

use hexe_core::pieces::{
    decode_ids, find_ci, observe_stored, unpack, Codec, PieceId, RecipeRef, RowSearch,
};

use super::load::{open_read_only, Corpus};
use super::measure::{
    median, scan_error, scan_options, search_mismatch, FullScan, Pieced, DECODE_CAP,
};
use super::{FileTime, Res};

/// Most pieces one stored recipe may name.
const MAX_RECIPE_PIECES: usize = 1 << 24;

/// An SQLite error as its class only (messages can quote values).
fn class(e: rusqlite::Error) -> String {
    match e.sqlite_error_code() {
        Some(code) => format!("SQLite error {code:?}"),
        None => "SQLite error".to_owned(),
    }
}

/// `page_count * page_size` of the database at `path`.
pub fn file_pages_bytes(path: &Path) -> Res<u64> {
    let conn = open_read_only(path)?;
    let pages: i64 = conn
        .pragma_query_value(None, "page_count", |r| r.get(0))
        .map_err(class)?;
    let size: i64 = conn
        .pragma_query_value(None, "page_size", |r| r.get(0))
        .map_err(class)?;
    Ok(u64::try_from(pages.saturating_mul(size)).unwrap_or(0))
}

/// Today's body search, run by SQLite on the input file: the matching
/// entry ids among the measured rows (sorted) and the median time.
pub fn sql_full_scan(
    corpus: &Corpus,
    path: &Path,
    needle: &[u8],
    full: &FullScan,
    runs: usize,
) -> Res<Duration> {
    let conn = open_read_only(path)?;
    conn.create_scalar_function(
        "hexe_icontains",
        2,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            let hay = ctx.get_raw(0).as_bytes_or_null().ok().flatten();
            let needle = ctx.get_raw(1).as_bytes_or_null().ok().flatten();
            Ok(match (hay, needle) {
                (Some(h), Some(n)) => find_ci(h, n).is_some(),
                _ => false,
            })
        },
    )
    .map_err(class)?;
    // The store's subquery, limited to the rows that were measured.
    let mut stmt = conn
        .prepare(
            "SELECT m.id FROM messages m \
             JOIN blobs rb ON rb.hash = m.req_hash \
             LEFT JOIN blobs sb ON sb.hash = m.resp_hash \
             WHERE m.id <= ?1 AND (hexe_icontains(rb.bytes, ?2) OR hexe_icontains(sb.bytes, ?2))",
        )
        .map_err(class)?;
    let measured: HashSet<i64> = corpus.rows.iter().map(|r| r.id).collect();
    let last = corpus.rows.last().map_or(0, |r| r.id);
    let mut times = Vec::new();
    // The first run is a warm-up and is not timed.
    for run in 0..=runs.max(1) {
        let start = Instant::now();
        let mut ids: Vec<i64> = stmt
            .query_map(params![last, needle], |r| r.get(0))
            .map_err(class)?
            .collect::<Result<_, _>>()
            .map_err(class)?;
        if run > 0 {
            times.push(start.elapsed());
        }
        ids.retain(|id| measured.contains(id));
        ids.sort_unstable();
        if ids != full.ids {
            return Err(search_mismatch(
                "SQLite full scan against the in-memory full scan",
                &ids,
                &full.ids,
            ));
        }
    }
    Ok(median(times))
}

/// A prototype database file in the scratch directory, removed on drop.
#[derive(Debug)]
pub struct Prototype {
    path: PathBuf,
    /// Size on disk after `VACUUM`.
    pub size: u64,
    what: String,
}

impl Drop for Prototype {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// A new, empty scratch database with bulk-load settings; temporary
/// tables (`VACUUM`) stay in memory, so nothing is written outside `path`.
fn create(path: &Path) -> Res<Connection> {
    let _ = std::fs::remove_file(path);
    let conn = Connection::open(path).map_err(class)?;
    conn.execute_batch(
        "PRAGMA journal_mode = OFF; PRAGMA synchronous = OFF; PRAGMA temp_store = MEMORY;",
    )
    .map_err(class)?;
    Ok(conn)
}

/// Compacts the scratch database and returns its size on disk.
fn finish(conn: Connection, path: &Path) -> Res<u64> {
    conn.execute_batch("VACUUM").map_err(class)?;
    drop(conn);
    std::fs::metadata(path)
        .map(|m| m.len())
        .map_err(|e| format!("cannot stat the prototype database: {e}"))
}

/// Builds today's layout from the measured rows (`blobs` and `messages`
/// with the store's indexes) in `dir` and returns its size on disk; the
/// file is removed again.
pub fn blob_layout_size(corpus: &Corpus, dir: &Path) -> Res<u64> {
    let (size, path) = blob_layout(corpus, dir)?;
    let _ = std::fs::remove_file(&path);
    Ok(size)
}

/// [`blob_layout_size`], keeping the file: its size and where it is (the
/// caller removes it).
pub fn blob_layout(corpus: &Corpus, dir: &Path) -> Res<(u64, std::path::PathBuf)> {
    let path = dir.join("prototype-blobs.sqlite");
    let mut conn = create(&path)?;
    conn.execute_batch(
        "CREATE TABLE blobs (hash BLOB PRIMARY KEY, len INTEGER NOT NULL, \
             bytes BLOB NOT NULL, refcount INTEGER NOT NULL);
         CREATE TABLE messages (id INTEGER PRIMARY KEY, req_hash BLOB NOT NULL, resp_hash BLOB);
         CREATE INDEX messages_req_hash ON messages(req_hash);
         CREATE INDEX messages_resp_hash ON messages(resp_hash);",
    )
    .map_err(class)?;
    let hashes: Vec<PieceId> = corpus.blobs.iter().map(|b| PieceId::of(b)).collect();
    let hash = |i: u32| hashes.get(i as usize).map(|h| h.as_bytes().to_vec());
    let tx = conn.transaction().map_err(class)?;
    {
        let mut blob = tx
            .prepare("INSERT INTO blobs (hash, len, bytes, refcount) VALUES (?, ?, ?, 1)")
            .map_err(class)?;
        for (bytes, h) in corpus.blobs.iter().zip(&hashes) {
            blob.execute(params![h.as_bytes().as_slice(), bytes.len() as i64, bytes])
                .map_err(class)?;
        }
        let mut msg = tx
            .prepare("INSERT INTO messages (id, req_hash, resp_hash) VALUES (?, ?, ?)")
            .map_err(class)?;
        for row in &corpus.rows {
            msg.execute(params![row.id, hash(row.req), row.resp.and_then(hash)])
                .map_err(class)?;
        }
    }
    tx.commit().map_err(class)?;
    let size = finish(conn, &path)?;
    Ok((size, path))
}

/// Reads one stored piece row: `(codec, bytes)` at columns `at`, `at + 1`.
fn stored_piece(row: &rusqlite::Row<'_>, at: usize) -> Res<(Codec, Vec<u8>)> {
    let codec: i64 = row.get(at).map_err(class)?;
    let codec = u8::try_from(codec)
        .ok()
        .and_then(Codec::from_u8)
        .ok_or("the prototype holds an unknown codec")?;
    let bytes = row.get_ref(at + 1).map_err(class)?;
    let bytes = bytes.as_blob().map_err(|_| "bad piece row")?;
    Ok((codec, bytes.to_vec()))
}

/// A recipe read from the prototype: piece ids and the head-line count.
type Stored = (Vec<i64>, usize);

/// Walks the recipes in row order and calls `each` with every row: its
/// entry id, request recipe and response recipe.
fn each_row(
    recipes: &mut rusqlite::Statement<'_>,
    mut each: impl FnMut(i64, &Stored, Option<&Stored>) -> Res<()>,
) -> Res<()> {
    let mut request: Option<(i64, Stored)> = None;
    let mut rows = recipes.query([]).map_err(class)?;
    while let Some(r) = rows.next().map_err(class)? {
        let entry: i64 = r.get(0).map_err(class)?;
        let side: i64 = r.get(1).map_err(class)?;
        let head: i64 = r.get(2).map_err(class)?;
        let enc = r.get_ref(3).map_err(class)?;
        let enc = enc.as_blob().map_err(|_| "bad recipe row")?;
        let ids: Vec<i64> = decode_ids(enc, MAX_RECIPE_PIECES)
            .map_err(|e| format!("a prototype recipe does not decode: {e}"))?
            .into_iter()
            .map(|id| id as i64)
            .collect();
        let recipe = (ids, usize::try_from(head).unwrap_or(0));
        match (side, request.take()) {
            (0, before) => {
                if let Some((id, req)) = before {
                    each(id, &req, None)?;
                }
                request = Some((entry, recipe));
            }
            (_, Some((id, req))) if id == entry => each(id, &req, Some(&recipe))?,
            _ => return Err("the prototype holds a response without its request".to_owned()),
        }
    }
    if let Some((id, req)) = request {
        each(id, &req, None)?;
    }
    Ok(())
}

impl Prototype {
    /// Builds the prototype piece database for `pieced` in `dir`: layout 4
    /// (packed pieces) with `zstd`, layout 3 (raw pieces) without.
    pub fn build(pieced: &Pieced<'_>, dir: &Path, zstd: bool) -> Res<Self> {
        let s = &pieced.stats;
        let layout = if zstd { "pieces+zstd" } else { "pieces" };
        let tag = s.template.as_ref().map_or_else(String::new, |t| {
            format!(
                "-template-{}{}",
                t.min_split,
                if t.requests { "-requests" } else { "" }
            )
        });
        let what = format!(
            "prototype file, avg {}/{}, {layout}{tag}",
            s.avg_text, s.avg_binary
        );
        let path = dir.join(format!(
            "prototype-{}-{}-{}{tag}.sqlite",
            s.avg_text,
            s.avg_binary,
            if zstd { "zstd" } else { "raw" }
        ));
        let mut conn = create(&path)?;
        // The piece tables carry the store's per-row costs too (schema v9:
        // the SHA-256 key, the reference count and the index on the first
        // 8 hash bytes), so the file size holds the real per-row overhead.
        conn.execute_batch(
            "CREATE TABLE pieces (id INTEGER PRIMARY KEY, hash BLOB NOT NULL, \
                 codec INTEGER NOT NULL, len INTEGER NOT NULL, refcount INTEGER NOT NULL, \
                 bytes BLOB NOT NULL);
             CREATE INDEX pieces_hash ON pieces(substr(hash, 1, 8));
             CREATE TABLE head_pieces (id INTEGER PRIMARY KEY, hash BLOB NOT NULL, \
                 codec INTEGER NOT NULL, len INTEGER NOT NULL, refcount INTEGER NOT NULL, \
                 bytes BLOB NOT NULL);
             CREATE INDEX head_pieces_hash ON head_pieces(substr(hash, 1, 8));
             CREATE TABLE recipes (entry_id INTEGER NOT NULL, side INTEGER NOT NULL, \
                 head INTEGER NOT NULL, ids BLOB NOT NULL, \
                 PRIMARY KEY (entry_id, side)) WITHOUT ROWID;",
        )
        .map_err(class)?;
        let tx = conn.transaction().map_err(class)?;
        {
            let insert = |table: &str| {
                tx.prepare(&format!(
                    "INSERT INTO {table} (id, hash, codec, len, refcount, bytes) \
                     VALUES (?, ?, ?, ?, ?, ?)"
                ))
                .map_err(class)
            };
            let (mut body, mut head) = (insert("pieces")?, insert("head_pieces")?);
            for index in 0..pieced.piece_count() {
                let raw = pieced.bytes(index)?;
                let (codec, stored) = if zstd {
                    pieced.stored(index)?
                } else {
                    (Codec::Raw, raw)
                };
                let piece = if pieced.is_head(index) {
                    &mut head
                } else {
                    &mut body
                };
                piece
                    .execute(params![
                        i64::from(index) + 1,
                        PieceId::of(raw).as_bytes().as_slice(),
                        codec.as_u8(),
                        raw.len() as i64,
                        i64::try_from(pieced.refs(index)).unwrap_or(i64::MAX),
                        stored
                    ])
                    .map_err(class)?;
            }
            let mut recipe = tx
                .prepare("INSERT INTO recipes (entry_id, side, head, ids) VALUES (?, ?, ?, ?)")
                .map_err(class)?;
            for row in &pieced.corpus.rows {
                let sides = [(0, Some(row.req)), (1, row.resp)];
                for (side, blob) in sides {
                    let Some(blob) = blob else { continue };
                    recipe
                        .execute(params![
                            row.id,
                            side,
                            pieced.head_count(blob) as i64,
                            pieced.encoded_recipe(blob)
                        ])
                        .map_err(class)?;
                }
            }
        }
        tx.commit().map_err(class)?;
        let size = finish(conn, &path)?;
        Ok(Self { path, size, what })
    }

    /// One two-pass search of the file: the matching entry ids and the
    /// time spent decoding (summed over the workers).
    fn search(
        &self,
        conn: &Connection,
        needle: &[u8],
        workers: usize,
    ) -> Res<(Vec<i64>, Duration)> {
        let opts = scan_options(workers);
        let mut one = conn
            .prepare(
                "SELECT codec, bytes FROM pieces WHERE id = ?1 \
                 UNION ALL SELECT codec, bytes FROM head_pieces WHERE id = ?1",
            )
            .map_err(class)?;
        let mut recipes = conn
            .prepare("SELECT entry_id, side, head, ids FROM recipes ORDER BY entry_id, side")
            .map_err(class)?;
        let looked_up = Cell::new(Duration::ZERO);
        // A piece by id, for the ones that were not fed and for the
        // reassembly of a long needle's candidates.
        let mut fetch = |id: i64| -> Res<Cow<'static, [u8]>> {
            let mut rows = one.query([id]).map_err(class)?;
            let row = rows.next().map_err(class)?;
            let (codec, stored) = stored_piece(row.ok_or("a recipe names a missing piece")?, 0)?;
            let start = Instant::now();
            let raw = unpack(&stored, codec, DECODE_CAP)
                .map(Cow::into_owned)
                .map_err(|e| format!("a prototype piece does not decode: {e}"))?;
            if codec != Codec::Raw {
                looked_up.set(looked_up.get() + start.elapsed());
            }
            Ok(Cow::Owned(raw))
        };
        let mut search = RowSearch::<i64, i64>::new(needle);
        // Feeds every piece of one table, in id order.
        let feed_table = |search: &mut RowSearch<i64, i64>, table: &str| -> Res<Duration> {
            let mut all = conn
                .prepare(&format!("SELECT id, codec, bytes FROM {table} ORDER BY id"))
                .map_err(class)?;
            let mut rows = all.query([]).map_err(class)?;
            let pieces = std::iter::from_fn(|| {
                let row = match rows.next() {
                    Ok(Some(row)) => row,
                    Ok(None) => return None,
                    Err(e) => return Some(Err(class(e))),
                };
                let id: i64 = match row.get(0) {
                    Ok(id) => id,
                    Err(e) => return Some(Err(class(e))),
                };
                Some(stored_piece(row, 1).map(|(codec, bytes)| (id, codec, bytes)))
            });
            let report = observe_stored(search.searcher(), pieces, &opts).map_err(scan_error)?;
            Ok(report.decode)
        };
        // Pass 1: the head lines.
        let mut spent = feed_table(&mut search, "head_pieces")?;
        let mut ids: Vec<i64> = Vec::new();
        each_row(&mut recipes, |id, req, resp| {
            let resp = resp.map(|r| RecipeRef::new(&r.0, r.1));
            if search.head_pass(id, RecipeRef::new(&req.0, req.1), resp, &mut fetch)? {
                ids.push(id);
            }
            Ok(())
        })?;
        if search.undecided() == 0 {
            return Ok((ids, spent + looked_up.get()));
        }
        // Pass 2: the body pieces the undecided rows name, by id when they
        // are listed, else the whole table.
        match search.take_wanted() {
            None => spent += feed_table(&mut search, "pieces")?,
            Some(wanted) => {
                let mut wanted: Vec<i64> = wanted.into_iter().collect();
                wanted.sort_unstable();
                let mut pick = conn
                    .prepare("SELECT codec, bytes FROM pieces WHERE id = ?1")
                    .map_err(class)?;
                let pieces = wanted.into_iter().filter_map(|id| {
                    let mut rows = match pick.query([id]) {
                        Ok(rows) => rows,
                        Err(e) => return Some(Err(class(e))),
                    };
                    match rows.next() {
                        // Not a body piece: a head line, which is known.
                        Ok(None) => None,
                        Ok(Some(row)) => {
                            Some(stored_piece(row, 0).map(|(codec, bytes)| (id, codec, bytes)))
                        }
                        Err(e) => Some(Err(class(e))),
                    }
                });
                spent += observe_stored(search.searcher(), pieces, &opts)
                    .map_err(scan_error)?
                    .decode;
            }
        }
        ids.clear();
        each_row(&mut recipes, |id, req, resp| {
            let resp = resp.map(|r| RecipeRef::new(&r.0, r.1));
            if search.body_pass(id, RecipeRef::new(&req.0, req.1), resp, &mut fetch)? {
                ids.push(id);
            }
            Ok(())
        })?;
        Ok((ids, spent + looked_up.get()))
    }

    /// The piece scan from the file for `needle` with `workers` threads:
    /// the median time and the median of the part spent decoding. Fails
    /// loudly (ids and counts only) when the matching entries differ from
    /// `full`.
    pub fn scan(
        &self,
        needle: &[u8],
        full: &FullScan,
        runs: usize,
        workers: usize,
    ) -> Res<FileTime> {
        let conn = open_read_only(&self.path)?;
        let (mut times, mut decodes) = (Vec::new(), Vec::new());
        // The first run is a warm-up and is not timed.
        for run in 0..=runs.max(1) {
            let start = Instant::now();
            let (ids, decode) = self.search(&conn, needle, workers)?;
            if run > 0 {
                times.push(start.elapsed());
                decodes.push(decode);
            }
            if ids != full.ids {
                return Err(search_mismatch(&self.what, &ids, &full.ids));
            }
        }
        Ok(FileTime {
            time: median(times),
            decode: median(decodes),
        })
    }
}
