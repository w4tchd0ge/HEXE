//! Text search over the piece store (`docs/design/piece-store.md` §7).
//!
//! A text filter ([`HistoryQuery::text`](super::HistoryQuery)) is answered
//! in two steps. Before the statement runs, [`TextSearch::prepare`] works
//! out the set of matching row ids on the same connection (the *prepass*);
//! the compiled SQL then tests `hexe_text_hit(token, e.id)` against that
//! set. One compile path therefore serves pages, counts, tallies, facets
//! and their windowed variants.
//!
//! What the set holds depends on the needle ([`TextMode`]):
//!
//! - **Head index.** A needle of three or more characters without NUL or
//!   a line break is looked up in `head_fts`, the trigram index over the
//!   distinct header lines (the tokenizer the old per-row index used, so a
//!   line matches exactly when it did); a row matches when a head line of
//!   its request or response does.
//! - **Head scan.** Any other needle is searched in the head-line pieces
//!   with the byte search and the seam logic of [`crate::pieces::search`],
//!   so a needle that spans two header lines still matches.
//! - **Bodies.** With `search_bodies` the whole request and the whole
//!   response are searched (heads first, bodies only for rows the heads
//!   left undecided), which is exactly
//!   `find_ci(request) || find_ci(response)`.
//!
//! `url` and `host` stay in `entries_fts` and are matched in the SQL.
//!
//! **Odd heads.** The old index held the first 64 KiB of a head as one
//! text. A head whose pieces do not line up with that (a line longer than
//! a piece, more lines than the head cutter takes, more than 64 KiB) is
//! read back and matched as that text was.
//!
//! **Cache.** The last hit sets are kept per needle and mode
//! ([`CACHE_SETS`] of them). A write never makes a kept set wrong for the
//! rows it covers, with one exception, so a set is *extended*, not thrown
//! away: rows are immutable once stored and ids are never reused, so new
//! rows (ids above the set's high-water mark) are evaluated and added, and
//! the rows a write changed in place (a pending row given its end,
//! [`TextSearch::row_changed`]) are evaluated again. Deleted rows are no
//! longer asked about. A set too far behind is worked out afresh.
//!
//! Why a kept set stays right, write by write (each has its test in
//! `tests/pieces.rs`):
//!
//! - *insert*: row ids are `AUTOINCREMENT`, so a new row's id is above
//!   every id a set covers; the set is extended from its high-water mark
//!   in the snapshot of the statement that uses it.
//! - *complete*: the one write that changes a row's bytes in place. The
//!   writer calls [`TextSearch::row_changed`] inside its transaction and
//!   again after the commit; a set notes the change counter *before* its
//!   snapshot's first read, so whichever side of the commit that snapshot
//!   fell on, a set kept from it sees a change counted after it and
//!   evaluates the row again. Evaluating a row twice is harmless.
//! - *delete* and *clear*: the set may still hold the id, but the
//!   statement only asks about rows it reads, and ids are never reused
//!   (not after a clear either), so a stale id answers no question.
//!   The head map is different (a head-only search walks its rows, and a
//!   deleted row's pieces may be gone): a delete lists its rows as changed
//!   on both sides of the commit, as `complete` does, and the map patches
//!   them to no lines; a clear bumps the map's generation on both sides,
//!   so a snapshot after it never uses a map from before it. A delete of
//!   more rows than the change list keeps makes kept sets start afresh.
//! - *a failed transaction*: nothing was committed, so nothing a set
//!   covers changed; a `row_changed` from it only costs a re-evaluation.
//! - *packing*: changes how a piece is stored, not its bytes; matching is
//!   on the bytes.
//!
//! The change list is bounded: a set older than the list reaches back is
//! worked out afresh, never trusted.
//!
//! **Head map.** The head modes do not read recipes: the rows' header-line
//! ids come from the [`HeadMap`](super::headmap), kept by the same rules
//! (extended by id, the rows the change list names read again, built
//! afresh after a clear). Past its caps the recipes are walked as before.
//!
//! **Windows.** The in-memory store's facet pass reads in id batches and
//! gives up its one connection between them; [`TextSearch::prepare_window`]
//! works out the hits of one batch only, with a [`Scan`] that remembers the
//! scanned pieces from batch to batch.

use std::borrow::Cow;
use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use rusqlite::functions::FunctionFlags;
use rusqlite::Connection;

use super::entry::{find_ci, HEAD_INDEX_BYTES};
use super::headmap::{HeadMap, OddLines};
use super::piecestore::{
    body_key, codec_of, damaged, head_key, opt_blob, read_prefix, stored_body, MAX_RECIPE_PIECES,
};
use super::query::fts_phrase;
use super::{HistoryError, HistoryResult};
use crate::pieces::head::{head_end, MAX_HEAD_PIECES};
use crate::pieces::{
    decode_recipe, observe_stored_exact, Codec, PieceSearcher, RecipeRef, RowSearch,
};
use crate::pieces::{ScanError, ScanOptions};

/// Name of the SQL function testing a row against the prepared hit set:
/// `hexe_text_hit(token, id)`.
pub(crate) const TEXT_HIT: &str = "hexe_text_hit";

/// Hit sets kept between queries.
const CACHE_SETS: usize = 2;

/// Most rows a kept set is extended by; further behind, it is worked out
/// afresh (in bulk, on worker threads).
const EXTEND_ROWS: i64 = 8192;

/// In-place row changes remembered for extending kept sets.
const CHANGES_KEPT: usize = 4096;

/// A head line at most this long needs no entry in the odd-lines table:
/// [`MAX_HEAD_PIECES`] of them stay within [`HEAD_INDEX_BYTES`].
pub(crate) const SMALL_LINE: usize = HEAD_INDEX_BYTES / MAX_HEAD_PIECES;
const _: () = assert!(SMALL_LINE * MAX_HEAD_PIECES <= HEAD_INDEX_BYTES);

/// Rows or pieces between two looks at the cancel flag.
const CANCEL_EVERY: u32 = 256;

/// How a needle is searched (see the module text).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextMode {
    /// Head lines through the trigram index.
    HeadIndex,
    /// Head lines by scanning their pieces.
    HeadScan,
    /// Whole messages by scanning pieces.
    Bodies,
    /// Whole messages by scanning, plus head lines through the index (its
    /// Unicode case folding finds what the byte scan does not).
    BodiesAndHeadIndex,
}

impl TextMode {
    /// The mode for `text` with or without body search.
    pub(crate) fn of(text: &str, bodies: bool) -> Self {
        match (head_indexed(text), bodies) {
            (true, false) => Self::HeadIndex,
            (false, false) => Self::HeadScan,
            // A head is part of its message: the scan of whole messages
            // finds everything the head scan would.
            (false, true) => Self::Bodies,
            (true, true) => Self::BodiesAndHeadIndex,
        }
    }

    const fn tag(self) -> char {
        match self {
            Self::HeadIndex => 'i',
            Self::HeadScan => 's',
            Self::Bodies => 'b',
            Self::BodiesAndHeadIndex => 'x',
        }
    }

    /// Head lines are looked up in `head_fts`.
    const fn indexed(self) -> bool {
        matches!(self, Self::HeadIndex | Self::BodiesAndHeadIndex)
    }

    /// Whole messages are scanned.
    const fn bodies(self) -> bool {
        matches!(self, Self::Bodies | Self::BodiesAndHeadIndex)
    }
}

/// True when `text` can be answered from a trigram index: at least three
/// characters and no NUL (FTS5 reads its query as a NUL-terminated string).
pub(crate) fn trigram_ok(text: &str) -> bool {
    text.chars().count() >= 3 && !text.contains('\0')
}

/// True when head lines are searched through `head_fts` for `text`: a
/// trigram needle that cannot span lines.
fn head_indexed(text: &str) -> bool {
    trigram_ok(text) && !text.contains(['\r', '\n'])
}

/// The first argument of [`TEXT_HIT`] for a filter: mode and needle.
pub(crate) fn token(text: &str, bodies: bool) -> String {
    let mut out = String::with_capacity(text.len() + 1);
    out.push(TextMode::of(text, bodies).tag());
    out.push_str(text);
    out
}

/// The matching row ids of one needle and mode.
pub(crate) type Hits = Arc<HashSet<i64>>;

/// The hit set a connection's running statement tests against: set by the
/// prepass under the connection's lock, read by [`TEXT_HIT`].
pub(crate) type HitSlot = Arc<Mutex<Option<(String, Hits)>>>;

type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// Registers [`TEXT_HIT`] on `conn`, reading `slot`. A statement whose
/// token was not prepared fails instead of answering from another needle's
/// rows. Not deterministic: the answer changes with the store.
pub(crate) fn register_text_hit(conn: &Connection, slot: HitSlot) -> HistoryResult<()> {
    conn.create_scalar_function(TEXT_HIT, 2, FunctionFlags::SQLITE_UTF8, move |ctx| {
        // The token is constant within a statement: the set is found once
        // and kept with the statement.
        let hits: Arc<Hits> = ctx.get_or_create_aux(0, |token| -> Result<Hits, BoxError> {
            let token = token.as_str()?;
            let slot = slot.lock().unwrap_or_else(PoisonError::into_inner);
            match slot.as_ref() {
                Some((ready, hits)) if ready == token => Ok(Arc::clone(hits)),
                _ => Err("history text search was not prepared for this statement".into()),
            }
        })?;
        let id = ctx.get_raw(1).as_i64().ok();
        Ok(id.is_some_and(|id| hits.contains(&id)))
    })?;
    Ok(())
}

/// A kept hit set.
#[derive(Debug)]
struct Kept {
    token: String,
    hits: Hits,
    /// Every row up to this id was evaluated.
    covered: i64,
    /// The change counter when the set's snapshot was taken.
    seen: u64,
}

/// Rows changed in place, newest last, each with the change counter.
#[derive(Debug, Default)]
struct Changes {
    seq: u64,
    /// Changes at or below this counter are no longer listed.
    floor: u64,
    recent: VecDeque<(u64, i64)>,
}

/// The store-wide part of text search: the kept hit sets and what changed
/// under them.
#[derive(Debug, Default)]
pub(crate) struct TextSearch {
    changes: Mutex<Changes>,
    cache: Mutex<Vec<Kept>>,
    /// Held while a set is worked out, so two connections asking for the
    /// same needle at once (a page and its facets) scan once.
    computing: Mutex<()>,
    /// The head map for head-only search ([`super::headmap`]). Only used
    /// while `computing` is held.
    heads: Mutex<HeadState>,
    /// Clears so far: a head map from an earlier generation is built
    /// afresh. Counted after the clear's commit.
    clears: AtomicU64,
    /// Rows deleted so far (a head map with too many stale rows is built
    /// afresh).
    removed: AtomicU64,
}

/// Evaluates a needle over some rows: the matching ids and the newest id read.
type RowEval<'a> = dyn FnMut(&Rows<'_>, &mut Poll<'_>) -> HistoryResult<(HashSet<i64>, i64)> + 'a;

/// What is known about the head map.
#[derive(Debug, Default)]
enum HeadState {
    /// Not built yet (or dropped).
    #[default]
    None,
    /// Built.
    Ready(Box<HeadMap>),
    /// Past a cap in this clear generation: head-only search walks the
    /// recipes.
    TooBig(u64),
}

/// When a prepass began, read before its snapshot's first read: the
/// change counter and the clear generation.
#[derive(Debug, Clone, Copy)]
struct Stamp {
    seq: u64,
    generation: u64,
}

impl TextSearch {
    /// The rows of a clear are gone (call inside its transaction and
    /// again after the commit).
    pub(crate) fn cleared(&self) {
        self.clears.fetch_add(1, Ordering::SeqCst);
    }

    /// `n` rows were deleted (call after the commit).
    pub(crate) fn rows_removed(&self, n: usize) {
        self.removed
            .fetch_add(u64::try_from(n).unwrap_or(u64::MAX), Ordering::SeqCst);
    }

    /// Runs `f` with the head map brought up to the snapshot `conn` reads
    /// (built on first use, extended by the new rows, the rows changed in
    /// place read again); `None` when the map is past its caps. Why the map
    /// stays right: a row the change list does not name after `seen` holds
    /// its current lines (inserted rows never change but by `complete`,
    /// which is listed), and the rows it names are read again from this
    /// snapshot, after which the map is right for `stamp.seq`.
    fn with_heads<R>(
        &self,
        conn: &Connection,
        stamp: Stamp,
        poll: &mut Poll<'_>,
        f: impl FnOnce(&HeadMap, &mut Poll<'_>) -> HistoryResult<R>,
    ) -> HistoryResult<Option<R>> {
        let mut state = self.heads.lock().unwrap_or_else(PoisonError::into_inner);
        let removed = self.removed.load(Ordering::SeqCst);
        let kept = match std::mem::take(&mut *state) {
            HeadState::TooBig(generation) if generation == stamp.generation => {
                *state = HeadState::TooBig(generation);
                return Ok(None);
            }
            HeadState::Ready(map) => {
                let stale = removed.saturating_sub(map.removed_at);
                let fresh_enough =
                    map.generation == stamp.generation && stale <= (map.len() / 2) as u64 + 1024;
                let changed = self.changed_since(map.seen.min(stamp.seq));
                match changed {
                    Some(changed) if fresh_enough => Some((map, changed)),
                    _ => None,
                }
            }
            _ => None,
        };
        let (mut map, changed) = kept.unwrap_or_else(|| {
            (
                Box::new(HeadMap::new(stamp.generation, stamp.seq, removed)),
                Vec::new(),
            )
        });
        // An error drops the map (it is built afresh next time).
        let from = map.len();
        let grown = {
            let mut check = || poll.check();
            match map.patch(conn, &changed, &mut check)? {
                Ok(()) => map.extend(conn, &mut check)?,
                too_big => too_big,
            }
        };
        if grown.is_ok() {
            map.settle_odd(from, &changed, odd_head);
        }
        if grown.is_err() {
            tracing::debug!(
                rows = map.len(),
                "head map past its caps; head search walks recipes"
            );
            *state = HeadState::TooBig(stamp.generation);
            return Ok(None);
        }
        map.seen = stamp.seq;
        let out = f(&map, poll);
        *state = HeadState::Ready(map);
        out.map(Some)
    }

    /// Row `id`'s bytes are being, or were, replaced in place. Writers call
    /// it on both sides of the commit, so a set whose snapshot was taken
    /// while the commit was under way evaluates the row again.
    pub(crate) fn row_changed(&self, id: i64) {
        let mut c = self.changes.lock().unwrap_or_else(PoisonError::into_inner);
        c.seq += 1;
        let seq = c.seq;
        c.recent.push_back((seq, id));
        if c.recent.len() > CHANGES_KEPT {
            if let Some((gone, _)) = c.recent.pop_front() {
                c.floor = gone;
            }
        }
    }

    /// The change counter now.
    fn seq(&self) -> u64 {
        self.changes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .seq
    }

    /// The rows changed after counter `seen`; `None` when the list no
    /// longer reaches back that far.
    fn changed_since(&self, seen: u64) -> Option<Vec<i64>> {
        let c = self.changes.lock().unwrap_or_else(PoisonError::into_inner);
        if seen < c.floor {
            return None;
        }
        let mut ids: Vec<i64> = c
            .recent
            .iter()
            .filter(|(seq, _)| *seq > seen)
            .map(|(_, id)| *id)
            .collect();
        ids.sort_unstable();
        ids.dedup();
        Some(ids)
    }

    /// The kept set for `token`, if any: its hits, high-water mark and
    /// change counter.
    fn kept(&self, token: &str) -> Option<(Hits, i64, u64)> {
        let cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        cache
            .iter()
            .find(|k| k.token == token)
            .map(|k| (Arc::clone(&k.hits), k.covered, k.seen))
    }

    /// The kept set for `token` when it is complete for the snapshot `conn`
    /// reads: no row above its high-water mark, no row changed since.
    fn current(&self, conn: &Connection, token: &str) -> HistoryResult<Option<Hits>> {
        let Some((hits, covered, seen)) = self.kept(token) else {
            return Ok(None);
        };
        if self.changed_since(seen).is_none_or(|ids| !ids.is_empty()) {
            return Ok(None);
        }
        Ok((newest_row(conn)? <= covered).then_some(hits))
    }

    /// Keeps `hits` for `token`.
    fn keep(&self, token: &str, hits: &Hits, covered: i64, seen: u64) {
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        cache.retain(|k| k.token != token);
        if cache.len() >= CACHE_SETS {
            cache.remove(0);
        }
        cache.push(Kept {
            token: token.to_owned(),
            hits: Arc::clone(hits),
            covered,
            seen,
        });
    }

    /// Makes `slot` hold the hit set for `text` (nothing to do without
    /// one), working it out on `conn` unless a kept set answers. `cancel`
    /// is polled during a scan; a cancelled prepass is
    /// [`HistoryError::Cancelled`]. Must run on the connection, and inside
    /// the read transaction, of the statement that follows, before that
    /// transaction's first read.
    pub(crate) fn prepare(
        &self,
        conn: &Connection,
        slot: &HitSlot,
        text: Option<&str>,
        bodies: bool,
        cancel: &dyn Fn() -> bool,
    ) -> HistoryResult<()> {
        let Some(text) = text.filter(|t| !t.is_empty()) else {
            return Ok(());
        };
        let token = token(text, bodies);
        // Before the first read: a change counted later is a change the
        // snapshot may not hold.
        let seen = self.seq();
        let stamp = Stamp {
            seq: seen,
            generation: self.clears.load(Ordering::SeqCst),
        };
        let hits = match self.current(conn, &token)? {
            Some(hits) => hits,
            None => {
                let _computing = loop {
                    match self.computing.try_lock() {
                        Ok(guard) => break guard,
                        Err(std::sync::TryLockError::Poisoned(p)) => break p.into_inner(),
                        Err(std::sync::TryLockError::WouldBlock) => {
                            if cancel() {
                                return Err(HistoryError::Cancelled);
                            }
                            std::thread::sleep(Duration::from_millis(1));
                        }
                    }
                };
                match self.current(conn, &token)? {
                    Some(hits) => hits,
                    None => {
                        let (hits, covered) =
                            self.work_out(conn, text, bodies, &token, stamp, cancel)?;
                        self.keep(&token, &hits, covered, seen);
                        hits
                    }
                }
            }
        };
        *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some((token, hits));
        Ok(())
    }

    /// The hit set for the snapshot `conn` reads and its high-water mark:
    /// a kept set extended by the rows it lacks, or a new one. Head-only
    /// needles are answered from the head map when it is within its caps.
    fn work_out(
        &self,
        conn: &Connection,
        text: &str,
        bodies: bool,
        token: &str,
        stamp: Stamp,
        cancel: &dyn Fn() -> bool,
    ) -> HistoryResult<(Hits, i64)> {
        let mut scan = Scan::new(text, bodies);
        let mut poll = Poll::new(cancel)?;
        if !scan.mode.bodies() {
            let mapped = self.with_heads(conn, stamp, &mut poll, |map, poll| {
                self.extend_or_all(conn, token, poll, &mut |rows, poll| {
                    scan.heads_by_map(conn, map, rows, poll)
                })
            })?;
            if let Some(done) = mapped {
                return Ok(done);
            }
        }
        self.extend_or_all(conn, token, &mut poll, &mut |rows, poll| match rows {
            Rows::All => scan.all(conn, poll),
            rows => scan.rows(conn, rows, poll),
        })
    }

    /// A kept set for `token` extended by `eval` of the rows it lacks and
    /// the rows changed since, or `eval` of every row.
    fn extend_or_all(
        &self,
        conn: &Connection,
        token: &str,
        poll: &mut Poll<'_>,
        eval: &mut RowEval<'_>,
    ) -> HistoryResult<(Hits, i64)> {
        if let Some((mut hits, covered, seen)) = self.kept(token) {
            if let Some(changed) = self.changed_since(seen) {
                let behind: i64 = conn
                    .prepare_cached("SELECT count(*) FROM messages WHERE id > ?")?
                    .query_row([covered], |r| r.get(0))?;
                if behind <= EXTEND_ROWS {
                    let (new, upto) = eval(&Rows::After(covered), poll)?;
                    let (again, _) = eval(&Rows::Ids(&changed), poll)?;
                    let set = Arc::make_mut(&mut hits);
                    for id in &changed {
                        set.remove(id);
                    }
                    set.extend(again);
                    set.extend(new);
                    return Ok((hits, covered.max(upto)));
                }
            }
        }
        let (hits, covered) = eval(&Rows::All, poll)?;
        Ok((Arc::new(hits), covered))
    }

    /// [`Self::prepare`] for the rows `lo < id <= hi` only (the in-memory
    /// store's batched facet pass): `scan` carries what was scanned from
    /// one batch to the next. A kept set that is complete answers at once.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn prepare_window(
        &self,
        conn: &Connection,
        slot: &HitSlot,
        text: Option<&str>,
        bodies: bool,
        window: (i64, i64),
        scan: &mut Option<Scan>,
        cancel: &dyn Fn() -> bool,
    ) -> HistoryResult<()> {
        let Some(text) = text.filter(|t| !t.is_empty()) else {
            return Ok(());
        };
        let token = token(text, bodies);
        let hits = match self.current(conn, &token)? {
            Some(hits) => hits,
            None => {
                let scan = scan.get_or_insert_with(|| Scan::new(text, bodies));
                let mut poll = Poll::new(cancel)?;
                let (hits, _) = scan.rows(conn, &Rows::Window(window.0, window.1), &mut poll)?;
                Arc::new(hits)
            }
        };
        *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some((token, hits));
        Ok(())
    }

    /// Rows in the head map (tests); `None` when not built or past its caps.
    #[cfg(test)]
    pub(crate) fn head_map_rows(&self) -> Option<usize> {
        match &*self.heads.lock().unwrap_or_else(PoisonError::into_inner) {
            HeadState::Ready(map) => Some(map.len()),
            _ => None,
        }
    }

    /// Sets kept right now (tests).
    #[cfg(test)]
    pub(crate) fn cached(&self) -> usize {
        self.cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }
}

/// The highest row id with stored messages (0: none).
fn newest_row(conn: &Connection) -> HistoryResult<i64> {
    Ok(conn
        .prepare_cached("SELECT max(id) FROM messages")?
        .query_row([], |r| r.get::<_, Option<i64>>(0))?
        .unwrap_or(0))
}

/// Polls a cancel flag every [`CANCEL_EVERY`] calls.
struct Poll<'a> {
    cancel: &'a dyn Fn() -> bool,
    n: u32,
}

impl<'a> Poll<'a> {
    /// A poll that starts with one look at the flag.
    fn new(cancel: &'a dyn Fn() -> bool) -> HistoryResult<Self> {
        if cancel() {
            return Err(HistoryError::Cancelled);
        }
        Ok(Self { cancel, n: 0 })
    }

    fn check(&mut self) -> HistoryResult<()> {
        self.n = self.n.wrapping_add(1);
        if self.n.is_multiple_of(CANCEL_EVERY) && (self.cancel)() {
            Err(HistoryError::Cancelled)
        } else {
            Ok(())
        }
    }
}

/// Which rows a walk visits.
enum Rows<'a> {
    /// Every row.
    All,
    /// Rows above an id.
    After(i64),
    /// Rows `lo < id <= hi`.
    Window(i64, i64),
    /// These rows.
    Ids(&'a [i64]),
}

/// One side of a row as the walk hands it out: its piece ids, how many of
/// them are head lines, and the stored recipe (for reading an odd head).
struct Side<'a> {
    ids: Vec<u64>,
    head: usize,
    raw: &'a [u8],
}

impl<'a> Side<'a> {
    /// Decodes the recipe `raw` of a message recorded as `recorded` bytes
    /// long: capped as a read caps it (pieces are never empty, so at most
    /// one per byte).
    fn decode(raw: &'a [u8], recorded: Option<i64>) -> HistoryResult<Self> {
        let recorded = recorded.and_then(|l| usize::try_from(l).ok()).unwrap_or(0);
        let (ids, head) = decode_recipe(raw, MAX_RECIPE_PIECES.min(recorded))
            .map_err(|_| damaged("a stored recipe does not decode"))?;
        Ok(Self { ids, head, raw })
    }

    fn head_ids(&self) -> &[u64] {
        self.ids.get(..self.head).unwrap_or(&self.ids)
    }

    /// The search keys, head lines first.
    fn keys(&self, out: &mut Vec<u64>) {
        out.clear();
        out.extend(self.ids.iter().enumerate().map(|(at, &id)| {
            if at < self.head {
                head_key(id)
            } else {
                body_key(id)
            }
        }));
    }
}

/// Walks the recipes of `rows` in id order: `each(id, request, response)`.
/// Returns the highest id visited (0: none).
fn each_row(
    conn: &Connection,
    rows: &Rows<'_>,
    poll: &mut Poll<'_>,
    mut each: impl FnMut(i64, &Side<'_>, Option<&Side<'_>>) -> HistoryResult<()>,
) -> HistoryResult<i64> {
    // With the recorded lengths, which cap the decoding as a read does. A
    // message row without its entry is never read, so it is not searched.
    const SELECT: &str = "SELECT m.id, m.req_recipe, m.resp_recipe, e.req_len, e.resp_len \
         FROM messages m JOIN entries e ON e.id = m.id";
    let mut newest = 0i64;
    let mut visit = |row: &rusqlite::Row<'_>, poll: &mut Poll<'_>| -> HistoryResult<()> {
        poll.check()?;
        let id: i64 = row.get(0)?;
        let request = opt_blob(row, 1)?.ok_or_else(|| damaged("a stored recipe is missing"))?;
        let request = Side::decode(request, row.get(3)?)?;
        let response = match opt_blob(row, 2)? {
            Some(raw) => Some(Side::decode(raw, row.get(4)?)?),
            None => None,
        };
        newest = newest.max(id);
        each(id, &request, response.as_ref())
    };
    match rows {
        Rows::All => {
            let mut stmt = conn.prepare_cached(&format!("{SELECT} ORDER BY m.id"))?;
            let mut found = stmt.query([])?;
            while let Some(row) = found.next()? {
                visit(row, poll)?;
            }
        }
        Rows::After(lo) => {
            let mut stmt =
                conn.prepare_cached(&format!("{SELECT} WHERE m.id > ? ORDER BY m.id"))?;
            let mut found = stmt.query([lo])?;
            while let Some(row) = found.next()? {
                visit(row, poll)?;
            }
        }
        Rows::Window(lo, hi) => {
            let mut stmt = conn.prepare_cached(&format!(
                "{SELECT} WHERE m.id > ? AND m.id <= ? ORDER BY m.id"
            ))?;
            let mut found = stmt.query([lo, hi])?;
            while let Some(row) = found.next()? {
                visit(row, poll)?;
            }
        }
        Rows::Ids(ids) => {
            let mut stmt = conn.prepare_cached(&format!("{SELECT} WHERE m.id = ?"))?;
            for id in *ids {
                let mut found = stmt.query([id])?;
                if let Some(row) = found.next()? {
                    visit(row, poll)?;
                }
            }
        }
    }
    Ok(newest)
}

/// What is known about head lines for one needle: the lines `head_fts`
/// matches and the lines that can make a head odd, both up to a line id
/// (lines are immutable and their ids never reused, so both only grow).
#[derive(Debug, Default)]
struct Lines {
    hits: HashSet<u64>,
    /// `id → (length, ends with a line feed)` for every line longer than
    /// [`SMALL_LINE`] or without its terminator.
    odd: OddLines,
    upto: i64,
}

impl Lines {
    /// Takes in the head lines added since the last call; `phrase` is the
    /// index query (none in the scanning modes). `odd`: also the odd lines
    /// (the head map keeps its own).
    fn refresh(
        &mut self,
        conn: &Connection,
        phrase: Option<&str>,
        odd: bool,
        poll: &mut Poll<'_>,
    ) -> HistoryResult<()> {
        let newest: i64 = conn
            .prepare_cached("SELECT max(id) FROM head_pieces")?
            .query_row([], |r| r.get::<_, Option<i64>>(0))?
            .unwrap_or(0);
        if newest <= self.upto {
            return Ok(());
        }
        if let Some(phrase) = phrase {
            let mut stmt = conn.prepare_cached(
                "SELECT rowid FROM head_fts WHERE head_fts MATCH ?1 AND rowid > ?2",
            )?;
            let mut rows = stmt.query(rusqlite::params![phrase, self.upto])?;
            while let Some(row) = rows.next()? {
                poll.check()?;
                self.hits.insert(row.get::<_, i64>(0)?.unsigned_abs());
            }
        }
        if !odd {
            self.upto = newest;
            return Ok(());
        }
        let small = i64::try_from(SMALL_LINE).unwrap_or(i64::MAX);
        let mut stmt = conn.prepare_cached(
            "SELECT id, length(bytes), substr(bytes, -1) = x'0a' FROM head_pieces \
             WHERE id > ?1 AND (length(bytes) > ?2 OR substr(bytes, -1) != x'0a')",
        )?;
        let mut rows = stmt.query([self.upto, small])?;
        while let Some(row) = rows.next()? {
            poll.check()?;
            let id: i64 = row.get(0)?;
            let len: i64 = row.get(1)?;
            let ends: bool = row.get(2)?;
            self.odd
                .insert(id.unsigned_abs(), (usize::try_from(len).unwrap_or(0), ends));
        }
        self.upto = newest;
        Ok(())
    }
}

/// True when the head pieces `head` are not exactly the lines the old
/// index held (`odd`: the odd lines): the head cutter may have stopped
/// early, a line was cut inside, or the head may be longer than
/// [`HEAD_INDEX_BYTES`].
fn odd_head(odd: &OddLines, head: &[u64]) -> bool {
    if head.len() >= MAX_HEAD_PIECES {
        return true;
    }
    if odd.is_empty() {
        return false;
    }
    let mut most = 0usize;
    for (at, id) in head.iter().enumerate() {
        match odd.get(id) {
            Some(&(len, ends)) => {
                if !ends && at + 1 < head.len() {
                    return true;
                }
                most = most.saturating_add(len);
            }
            None => most = most.saturating_add(SMALL_LINE),
        }
    }
    most > HEAD_INDEX_BYTES
}

/// The stored recipe of row `id`'s request or response, `None` when the
/// snapshot `conn` reads holds no such row or no response.
fn stored_recipe(conn: &Connection, id: i64, response: bool) -> HistoryResult<Option<Vec<u8>>> {
    let sql = if response {
        "SELECT resp_recipe FROM messages WHERE id = ?"
    } else {
        "SELECT req_recipe FROM messages WHERE id = ?"
    };
    let mut stmt = conn.prepare_cached(sql)?;
    let mut rows = stmt.query([id])?;
    match rows.next()? {
        Some(row) => Ok(opt_blob(row, 0)?.map(<[u8]>::to_vec)),
        None => Ok(None),
    }
}

/// The head of a stored message as the old index held it: the bytes up to
/// the body, at most [`HEAD_INDEX_BYTES`], as lossy text.
fn old_head_text(
    conn: &Connection,
    id: i64,
    recipe: &[u8],
    response: bool,
) -> HistoryResult<String> {
    let sql = if response {
        "SELECT resp_len FROM entries WHERE id = ?"
    } else {
        "SELECT req_len FROM entries WHERE id = ?"
    };
    let len: Option<i64> = conn
        .prepare_cached(sql)?
        .query_row([id], |r| r.get(0))
        .or_else(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            e => Err(e),
        })?;
    let len = len.and_then(|l| u64::try_from(l).ok()).unwrap_or(0);
    // A little past the cap, so a separator ending right at it is seen.
    let start = read_prefix(conn, recipe, len, HEAD_INDEX_BYTES + 4)?;
    let end = head_end(&start).min(HEAD_INDEX_BYTES);
    Ok(String::from_utf8_lossy(start.get(..end).unwrap_or(&start)).into_owned())
}

/// The trigram tokenizer's view of a text: NUL is not indexed and case is
/// folded per character.
fn trigram_fold(text: &str) -> String {
    text.chars()
        .filter(|&c| c != '\0')
        .flat_map(char::to_lowercase)
        .collect()
}

/// One piece by search key, for the pieces a searcher does not remember
/// and for the candidates of a long needle.
fn fetch(conn: &Connection, key: u64) -> HistoryResult<Cow<'static, [u8]>> {
    let id = i64::try_from(key >> 1).map_err(|_| damaged("a stored recipe does not decode"))?;
    if key & 1 == 0 {
        let mut stmt = conn.prepare_cached("SELECT bytes FROM head_pieces WHERE id = ?")?;
        let mut rows = stmt.query([id])?;
        let row = rows
            .next()?
            .ok_or_else(|| damaged("a recipe names a missing piece"))?;
        let bytes = row
            .get_ref(0)?
            .as_blob()
            .map_err(|_| damaged("a stored piece is not bytes"))?;
        Ok(Cow::Owned(bytes.to_vec()))
    } else {
        let mut stmt = conn.prepare_cached("SELECT codec, len, bytes FROM pieces WHERE id = ?")?;
        let mut rows = stmt.query([id])?;
        let row = rows
            .next()?
            .ok_or_else(|| damaged("a recipe names a missing piece"))?;
        let raw = stored_body(row, 0, crate::pieces::chunk::MAX_PIECE)?;
        Ok(Cow::Owned(raw.into_owned()))
    }
}

/// A scan failure as a store error.
fn scan_failed(e: ScanError<HistoryError>) -> HistoryError {
    match e {
        ScanError::Source(e) => e,
        ScanError::Codec(_) => damaged("a stored piece does not decode"),
        ScanError::Worker => HistoryError::Worker("a search worker failed".to_owned()),
    }
}

/// One needle being searched: what its scans remember (each distinct piece
/// is scanned once, however many rows and batches name it).
pub(crate) struct Scan {
    mode: TextMode,
    needle: String,
    /// The needle as the trigram tokenizer folds it (odd heads).
    folded: String,
    /// The index query.
    phrase: String,
    search: RowSearch<u64, i64>,
    lines: Lines,
    /// Scratch: search keys of the row at hand.
    req_keys: Vec<u64>,
    resp_keys: Vec<u64>,
}

impl Scan {
    /// A scan for `text` with or without body search.
    pub(crate) fn new(text: &str, bodies: bool) -> Self {
        Self {
            mode: TextMode::of(text, bodies),
            needle: text.to_owned(),
            folded: trigram_fold(text),
            phrase: fts_phrase(text),
            search: RowSearch::new(text.as_bytes()),
            lines: Lines::default(),
            req_keys: Vec::new(),
            resp_keys: Vec::new(),
        }
    }

    fn refresh_lines(&mut self, conn: &Connection, poll: &mut Poll<'_>) -> HistoryResult<()> {
        let phrase = self.mode.indexed().then_some(self.phrase.as_str());
        self.lines.refresh(conn, phrase, true, poll)
    }

    /// The head-line answer for one side in the head modes: through the
    /// index, by scanning, or (an odd head) on the text the old index held.
    fn head_matches(
        &mut self,
        conn: &Connection,
        id: i64,
        side: &Side<'_>,
        response: bool,
    ) -> HistoryResult<bool> {
        let odd = odd_head(&self.lines.odd, side.head_ids());
        self.head_ids_match(conn, id, side.head_ids(), odd, Some(side.raw), response)
    }

    /// [`Self::head_matches`] on head-line ids: `odd` says whether the head
    /// is odd, `raw` is the stored recipe (read when an odd head needs it
    /// and it is not given; a row this snapshot does not hold matches
    /// nothing).
    fn head_ids_match(
        &mut self,
        conn: &Connection,
        id: i64,
        head: &[u64],
        odd: bool,
        raw: Option<&[u8]>,
        response: bool,
    ) -> HistoryResult<bool> {
        if odd {
            let fetched;
            let raw = match raw {
                Some(raw) => raw,
                None => {
                    fetched = stored_recipe(conn, id, response)?;
                    match &fetched {
                        Some(raw) => raw.as_slice(),
                        None => return Ok(false),
                    }
                }
            };
            let text = old_head_text(conn, id, raw, response)?;
            return Ok(if self.mode.indexed() {
                trigram_fold(&text).contains(&self.folded)
            } else {
                find_ci(text.as_bytes(), self.needle.as_bytes()).is_some()
            });
        }
        if self.mode.indexed() {
            let lines = &self.lines.hits;
            return Ok(!lines.is_empty() && head.iter().any(|id| lines.contains(id)));
        }
        self.req_keys.clear();
        self.req_keys.extend(head.iter().map(|&id| head_key(id)));
        self.search
            .searcher()
            .recipe_matches(&self.req_keys, |key| fetch(conn, key))
    }

    /// The head modes with the head map: the rows `rows` of the snapshot
    /// `conn` reads, evaluated on the map's line ids without reading a
    /// recipe (but for an odd head). Returns the matching ids and the
    /// highest id visited (0: none).
    fn heads_by_map(
        &mut self,
        conn: &Connection,
        map: &HeadMap,
        rows: &Rows<'_>,
        poll: &mut Poll<'_>,
    ) -> HistoryResult<(HashSet<i64>, i64)> {
        let phrase = self.mode.indexed().then_some(self.phrase.as_str());
        self.lines.refresh(conn, phrase, false, poll)?;
        if matches!(rows, Rows::All) && self.mode == TextMode::HeadScan {
            self.feed_heads(conn, poll)?;
        }
        // The map may hold rows newer than this snapshot: not asked about.
        let newest = newest_row(conn)?;
        let ids = map.ids();
        let visit: Vec<usize> = match rows {
            Rows::All => (0..ids.len()).collect(),
            Rows::After(lo) => (ids.partition_point(|id| id <= lo)..ids.len()).collect(),
            Rows::Window(lo, hi) => {
                (ids.partition_point(|id| id <= lo)..ids.partition_point(|id| id <= hi)).collect()
            }
            Rows::Ids(wanted) => wanted
                .iter()
                .filter_map(|id| ids.binary_search(id).ok())
                .collect(),
        };
        let mut hits = HashSet::new();
        let mut visited = 0i64;
        let mut head = Vec::new();
        let indexed = self.mode.indexed();
        // No line holds the needle: only a head matched on its text can.
        let no_line = indexed && self.lines.hits.is_empty();
        for at in visit {
            let Some(&id) = ids.get(at) else { continue };
            if id > newest {
                continue;
            }
            poll.check()?;
            visited = visited.max(id);
            let sides = map.odd_sides_at(at);
            if no_line && sides == 0 {
                continue;
            }
            let (request, response) = map.heads_at(at);
            for (side, is_response, bit) in [(request, false, 1u8), (response, true, 2u8)] {
                if side.is_empty() {
                    continue;
                }
                let odd = sides & bit != 0;
                let found = if indexed && !odd {
                    let lines = &self.lines.hits;
                    side.iter().any(|&line| lines.contains(&u64::from(line)))
                } else {
                    head.clear();
                    head.extend(side.iter().map(|&line| u64::from(line)));
                    self.head_ids_match(conn, id, &head, odd, None, is_response)?
                };
                if found {
                    hits.insert(id);
                    break;
                }
            }
        }
        Ok((hits, visited))
    }

    /// The head-line answer for a row in the modes that have one of their
    /// own (index or head scan); false in plain body mode.
    fn row_head_matches(
        &mut self,
        conn: &Connection,
        id: i64,
        request: &Side<'_>,
        response: Option<&Side<'_>>,
    ) -> HistoryResult<bool> {
        if self.mode == TextMode::Bodies {
            return Ok(false);
        }
        if self.head_matches(conn, id, request, false)? {
            return Ok(true);
        }
        match response {
            Some(response) => self.head_matches(conn, id, response, true),
            None => Ok(false),
        }
    }

    /// Pass 1 of the body scan for a row: its head lines.
    fn body_head_pass(
        &mut self,
        conn: &Connection,
        id: i64,
        request: &Side<'_>,
        response: Option<&Side<'_>>,
    ) -> HistoryResult<bool> {
        request.keys(&mut self.req_keys);
        let response = response.map(|side| {
            side.keys(&mut self.resp_keys);
            RecipeRef::new(&self.resp_keys, side.head)
        });
        let request = RecipeRef::new(&self.req_keys, request.head);
        self.search
            .head_pass(id, request, response, |key| fetch(conn, key))
    }

    /// Pass 2 of the body scan for a row: the whole messages.
    fn body_pass(
        &mut self,
        conn: &Connection,
        id: i64,
        request: &Side<'_>,
        response: Option<&Side<'_>>,
    ) -> HistoryResult<bool> {
        request.keys(&mut self.req_keys);
        let response = response.map(|side| {
            side.keys(&mut self.resp_keys);
            RecipeRef::new(&self.resp_keys, side.head)
        });
        let request = RecipeRef::new(&self.req_keys, request.head);
        self.search
            .body_pass(id, request, response, |key| fetch(conn, key))
    }

    /// Evaluates `rows` one by one, fetching the pieces they name as they
    /// come (what was scanned before is remembered). Returns the matching
    /// ids and the highest id visited.
    fn rows(
        &mut self,
        conn: &Connection,
        rows: &Rows<'_>,
        poll: &mut Poll<'_>,
    ) -> HistoryResult<(HashSet<i64>, i64)> {
        self.refresh_lines(conn, poll)?;
        let mut hits = HashSet::new();
        let newest = each_row(conn, rows, poll, |id, request, response| {
            let hit = self.row_head_matches(conn, id, request, response)?
                || (self.mode.bodies()
                    && (self.body_head_pass(conn, id, request, response)?
                        || self.body_pass(conn, id, request, response)?));
            if hit {
                hits.insert(id);
            }
            Ok(())
        })?;
        // The list of wanted body pieces is for the bulk scan only.
        if self.mode.bodies() {
            drop(self.search.take_wanted());
        }
        Ok((hits, newest))
    }

    /// Evaluates every row, in bulk: all head lines are scanned first, then
    /// (body modes) the body pieces of the rows the heads left undecided,
    /// unpacked and scanned on worker threads.
    fn all(
        &mut self,
        conn: &Connection,
        poll: &mut Poll<'_>,
    ) -> HistoryResult<(HashSet<i64>, i64)> {
        self.refresh_lines(conn, poll)?;
        if self.mode != TextMode::HeadIndex {
            self.feed_heads(conn, poll)?;
        }
        let mut hits = HashSet::new();
        let newest = each_row(conn, &Rows::All, poll, |id, request, response| {
            let hit = self.row_head_matches(conn, id, request, response)?
                || (self.mode.bodies() && self.body_head_pass(conn, id, request, response)?);
            if hit {
                hits.insert(id);
            }
            Ok(())
        })?;
        if !self.mode.bodies() || self.search.undecided() == 0 {
            return Ok((hits, newest));
        }
        self.feed_bodies(conn, poll)?;
        // The same snapshot: the second walk visits the same rows.
        each_row(conn, &Rows::All, poll, |id, request, response| {
            if !hits.contains(&id) && self.body_pass(conn, id, request, response)? {
                hits.insert(id);
            }
            Ok(())
        })?;
        Ok((hits, newest))
    }

    /// Scans every head-line piece once (keys: [`head_key`]).
    fn feed_heads(&mut self, conn: &Connection, poll: &mut Poll<'_>) -> HistoryResult<()> {
        let searcher: &mut PieceSearcher<u64> = self.search.searcher();
        let mut stmt = conn.prepare_cached("SELECT id, bytes FROM head_pieces ORDER BY id")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            poll.check()?;
            let id: i64 = row.get(0)?;
            let bytes = row
                .get_ref(1)?
                .as_blob()
                .map_err(|_| damaged("a stored piece is not bytes"))?;
            searcher.observe(head_key(id.unsigned_abs()), bytes);
        }
        Ok(())
    }

    /// Unpacks and scans the body pieces the undecided rows name (all of
    /// them when most rows are undecided) on worker threads. A piece must
    /// unpack to exactly its recorded length, as for a read: a damaged
    /// piece fails the search, it never makes a hit on a row a read refuses.
    fn feed_bodies(&mut self, conn: &Connection, poll: &mut Poll<'_>) -> HistoryResult<()> {
        let opts = ScanOptions::default();
        type Stored = (u64, Codec, Vec<u8>, usize);
        let piece = |row: &rusqlite::Row<'_>, id: i64| -> HistoryResult<Stored> {
            let codec = codec_of(row.get(0)?)?;
            let len = usize::try_from(row.get::<_, i64>(1)?)
                .ok()
                .filter(|&l| l <= crate::pieces::chunk::MAX_PIECE)
                .ok_or_else(|| damaged("a stored piece has an absurd length"))?;
            let stored = row
                .get_ref(2)?
                .as_blob()
                .map_err(|_| damaged("a stored piece is not bytes"))?;
            Ok((body_key(id.unsigned_abs()), codec, stored.to_vec(), len))
        };
        match self.search.take_wanted() {
            None => {
                let mut stmt =
                    conn.prepare_cached("SELECT codec, len, bytes, id FROM pieces ORDER BY id")?;
                let mut rows = stmt.query([])?;
                let pieces = std::iter::from_fn(|| {
                    if let Err(e) = poll.check() {
                        return Some(Err(e));
                    }
                    match rows.next() {
                        Ok(Some(row)) => Some(
                            row.get::<_, i64>(3)
                                .map_err(HistoryError::from)
                                .and_then(|id| piece(row, id)),
                        ),
                        Ok(None) => None,
                        Err(e) => Some(Err(e.into())),
                    }
                });
                observe_stored_exact(self.search.searcher(), pieces, &opts).map_err(scan_failed)?;
            }
            Some(wanted) => {
                let mut wanted: Vec<u64> = wanted.into_iter().filter(|k| k & 1 == 1).collect();
                wanted.sort_unstable();
                let mut stmt =
                    conn.prepare_cached("SELECT codec, len, bytes FROM pieces WHERE id = ?")?;
                let pieces = wanted.into_iter().map(|key| {
                    poll.check()?;
                    let id = i64::try_from(key >> 1)
                        .map_err(|_| damaged("a stored recipe does not decode"))?;
                    let mut rows = stmt.query([id])?;
                    match rows.next()? {
                        Some(row) => piece(row, id),
                        None => Err(damaged("a recipe names a missing piece")),
                    }
                });
                observe_stored_exact(self.search.searcher(), pieces, &opts).map_err(scan_failed)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_follow_the_needle() {
        assert_eq!(TextMode::of("abc", false), TextMode::HeadIndex);
        assert_eq!(TextMode::of("ab", false), TextMode::HeadScan);
        assert_eq!(TextMode::of("a\0bc", false), TextMode::HeadScan);
        assert_eq!(TextMode::of("a\r\nb", false), TextMode::HeadScan);
        assert_eq!(TextMode::of("ab", true), TextMode::Bodies);
        assert_eq!(TextMode::of("a\nbc", true), TextMode::Bodies);
        assert_eq!(TextMode::of("abc", true), TextMode::BodiesAndHeadIndex);
        // Characters, not bytes.
        assert_eq!(TextMode::of("éé", false), TextMode::HeadScan);
        assert_eq!(TextMode::of("ééé", false), TextMode::HeadIndex);
    }

    #[test]
    fn tokens_differ_by_mode_and_needle() {
        assert_ne!(token("abc", false), token("abc", true));
        assert_ne!(token("abc", false), token("abd", false));
        assert_eq!(token("abc", false), "iabc");
    }

    #[test]
    fn changes_are_listed_until_the_list_is_full() {
        let t = TextSearch::default();
        assert_eq!(t.changed_since(0), Some(Vec::new()));
        t.row_changed(7);
        t.row_changed(7);
        t.row_changed(3);
        assert_eq!(t.changed_since(0), Some(vec![3, 7]));
        assert_eq!(t.changed_since(2), Some(vec![3]));
        assert_eq!(t.changed_since(3), Some(Vec::new()));
        for id in 0..=CHANGES_KEPT as i64 {
            t.row_changed(id);
        }
        assert_eq!(t.changed_since(0), None, "too far behind");
    }
}
