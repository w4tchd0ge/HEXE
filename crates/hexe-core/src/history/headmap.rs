//! The head map: row id → the ids of its header-line pieces, in memory, for
//! head-only text search (decision "PS3 review decisions" (5)).
//!
//! A head-only search looks a needle up in the header lines and then needs
//! the rows naming a matching line. Without the map that means reading and
//! decoding every row's recipes for every new needle; with it, the rows are
//! a walk over two flat arrays. The map is built once on the first head-only
//! search, on the connection and in the snapshot of that search, and then
//! kept up to date the way the kept hit sets are
//! ([`super::textsearch`] says why each write leaves it right):
//!
//! - new rows (ids above [`HeadMap::covered`]) are appended in id order;
//! - a row changed in place (`complete`) is read again into
//!   [`HeadMap::patched`], which is folded into the arrays when it grows;
//! - a deleted row is listed as changed too and patched to no lines (its
//!   pieces may be gone), and stays as a stale id; when more than half the
//!   rows are stale, or after a clear, the map is built afresh.
//!
//! It also keeps the needle-independent part of the head search: the "odd"
//! header lines ([`HeadMap::odd`]), extended by piece id like the rows.
//!
//! **Memory.** About 16 B per row plus 4 B per header line of its request
//! and response (typically 20 to 30 lines an exchange: about 100 to 140 B a
//! row, 10 to 14 MB per 100,000 rows), plus about 40 B per odd line. Caps:
//! [`MAX_ROWS`] rows, [`MAX_LINES`] line ids, [`MAX_ODD`] odd lines (about
//! 100 MB at the very worst); a project past a cap, or with a piece id that
//! does not fit 32 bits, is searched by walking the recipes as before.

use std::collections::HashMap;

use rusqlite::{Connection, Row};

use super::piecestore::{damaged, opt_blob, MAX_RECIPE_PIECES};
use super::HistoryResult;
use crate::pieces::decode_recipe_head;

/// Most rows a map holds.
pub(crate) const MAX_ROWS: usize = 2 * 1024 * 1024;
/// Most header-line ids a map holds.
pub(crate) const MAX_LINES: usize = 16 * 1024 * 1024;
/// Most odd lines a map holds.
pub(crate) const MAX_ODD: usize = 1024 * 1024;
/// Rows patched in place before they are folded into the arrays.
const MAX_PATCHED: usize = 4096;

/// The rows of a map's extension or patch: id, recipes, recorded lengths.
const ROWS_AFTER: &str = "SELECT m.id, m.req_recipe, m.resp_recipe, e.req_len, e.resp_len \
     FROM messages m JOIN entries e ON e.id = m.id WHERE m.id > ?1 ORDER BY m.id";
const ROW: &str = "SELECT m.id, m.req_recipe, m.resp_recipe, e.req_len, e.resp_len \
     FROM messages m JOIN entries e ON e.id = m.id WHERE m.id = ?1";

/// `id → (length, ends with a line feed)` for every header line longer
/// than the text search's small-line limit or without its terminator.
pub(crate) type OddLines = HashMap<u64, (usize, bool)>;

/// A map past one of its caps: the caller searches without it.
#[derive(Debug)]
pub(crate) struct TooBig;

/// The head map (see the module text).
#[derive(Debug, Default)]
pub(crate) struct HeadMap {
    /// Row ids, ascending.
    rows: Vec<i64>,
    /// Two per row: where its request's and its response's line ids end
    /// in `lines`.
    ends: Vec<u32>,
    /// Header-line piece ids, row after row, request then response.
    lines: Vec<u32>,
    /// Rows read again after a change in place: line ids and how many of
    /// them are the request's.
    patched: HashMap<i64, (Box<[u32]>, usize)>,
    /// Per row: bit 0 its request's head has an odd line (see
    /// [`Self::settle_odd`]), bit 1 its response's.
    odd_sides: Vec<u8>,
    /// The odd header lines up to `odd_upto`.
    pub(crate) odd: OddLines,
    odd_upto: i64,
    /// Every row up to this id is in the map.
    pub(crate) covered: i64,
    /// The text search's change counter the map is right for: a row not
    /// changed after it holds its current lines.
    pub(crate) seen: u64,
    /// The clear generation it was built in.
    pub(crate) generation: u64,
    /// The removal counter when it was built.
    pub(crate) removed_at: u64,
}

impl HeadMap {
    /// An empty map for `generation`, `seen` and the removal counter.
    pub(crate) fn new(generation: u64, seen: u64, removed_at: u64) -> Self {
        Self {
            generation,
            seen,
            removed_at,
            ..Self::default()
        }
    }

    /// Rows in the map (stale ones included).
    pub(crate) fn len(&self) -> usize {
        self.rows.len()
    }

    /// The row ids, ascending.
    pub(crate) fn ids(&self) -> &[i64] {
        &self.rows
    }

    /// The request's and the response's header-line ids of the row at
    /// position `at` of [`Self::ids`].
    pub(crate) fn heads_at(&self, at: usize) -> (&[u32], &[u32]) {
        let Some(&id) = self.rows.get(at) else {
            return (&[], &[]);
        };
        if let Some((lines, request)) = (!self.patched.is_empty())
            .then(|| self.patched.get(&id))
            .flatten()
        {
            let (req, resp) = lines.split_at((*request).min(lines.len()));
            return (req, resp);
        }
        let start = match at.checked_sub(1) {
            Some(before) => self.end(2 * before + 1),
            None => 0,
        };
        let (mid, end) = (self.end(2 * at), self.end(2 * at + 1));
        let req = self.lines.get(start..mid).unwrap_or_default();
        let resp = self.lines.get(mid..end).unwrap_or_default();
        (req, resp)
    }

    /// Which sides of the row at `at` have a head with an odd line (bit 0
    /// request, bit 1 response); such a head is matched on its text.
    pub(crate) fn odd_sides_at(&self, at: usize) -> u8 {
        self.odd_sides.get(at).copied().unwrap_or(0b11)
    }

    /// Works out [`Self::odd_sides_at`] for the rows from position `from`
    /// on and the rows `also` (patched), once [`Self::odd`] holds every
    /// line they name (after [`Self::extend`]); `is_odd` judges one head.
    /// The odd lines only ever grow and a row's lines are fixed, so a
    /// settled row stays right.
    pub(crate) fn settle_odd(
        &mut self,
        from: usize,
        also: &[i64],
        is_odd: impl Fn(&OddLines, &[u64]) -> bool,
    ) {
        self.odd_sides.resize(self.rows.len(), 0b11);
        let mut head = Vec::new();
        let patched = also
            .iter()
            .filter_map(|id| self.rows.binary_search(id).ok());
        let at: Vec<usize> = (from..self.rows.len()).chain(patched).collect();
        for at in at {
            let (request, response) = self.heads_at(at);
            let mut sides = 0u8;
            for (bit, side) in [(1u8, request), (2u8, response)] {
                head.clear();
                head.extend(side.iter().map(|&line| u64::from(line)));
                if !head.is_empty() && is_odd(&self.odd, &head) {
                    sides |= bit;
                }
            }
            if let Some(slot) = self.odd_sides.get_mut(at) {
                *slot = sides;
            }
        }
    }

    fn end(&self, at: usize) -> usize {
        self.ends.get(at).map_or(0, |&e| e as usize)
    }

    /// Appends the rows above [`Self::covered`] and the head lines above
    /// the last one seen, from the snapshot `conn` reads. `check` is
    /// called per row (cancellation).
    pub(crate) fn extend(
        &mut self,
        conn: &Connection,
        check: &mut dyn FnMut() -> HistoryResult<()>,
    ) -> HistoryResult<Result<(), TooBig>> {
        let mut stmt = conn.prepare_cached(ROWS_AFTER)?;
        let mut rows = stmt.query([self.covered])?;
        let mut scratch = Vec::new();
        while let Some(row) = rows.next()? {
            check()?;
            let id: i64 = row.get(0)?;
            let Ok(request) = heads_of(row, &mut scratch)? else {
                return Ok(Err(TooBig));
            };
            if self.rows.len() >= MAX_ROWS || self.lines.len() + scratch.len() > MAX_LINES {
                return Ok(Err(TooBig));
            }
            self.lines.extend_from_slice(&scratch);
            // Both fit: `lines` stays under MAX_LINES, far below u32::MAX.
            let resp_end = u32::try_from(self.lines.len()).unwrap_or(u32::MAX);
            let req_end = resp_end
                .saturating_sub(u32::try_from(scratch.len().saturating_sub(request)).unwrap_or(0));
            self.ends.extend([req_end, resp_end]);
            self.rows.push(id);
            self.covered = self.covered.max(id);
        }
        self.extend_odd(conn, check)
    }

    /// Takes in the odd head lines added since the last call.
    fn extend_odd(
        &mut self,
        conn: &Connection,
        check: &mut dyn FnMut() -> HistoryResult<()>,
    ) -> HistoryResult<Result<(), TooBig>> {
        let small = i64::try_from(super::textsearch::SMALL_LINE).unwrap_or(i64::MAX);
        let mut stmt = conn.prepare_cached(
            "SELECT id, length(bytes), substr(bytes, -1) = x'0a' FROM head_pieces \
             WHERE id > ?1 AND (length(bytes) > ?2 OR substr(bytes, -1) != x'0a') ORDER BY id",
        )?;
        let mut rows = stmt.query([self.odd_upto, small])?;
        while let Some(row) = rows.next()? {
            check()?;
            if self.odd.len() >= MAX_ODD {
                return Ok(Err(TooBig));
            }
            let id: i64 = row.get(0)?;
            let len: i64 = row.get(1)?;
            let ends: bool = row.get(2)?;
            self.odd
                .insert(id.unsigned_abs(), (usize::try_from(len).unwrap_or(0), ends));
        }
        let newest: i64 = conn
            .prepare_cached("SELECT max(id) FROM head_pieces")?
            .query_row([], |r| r.get::<_, Option<i64>>(0))?
            .unwrap_or(0);
        self.odd_upto = self.odd_upto.max(newest);
        Ok(Ok(()))
    }

    /// Reads the rows `ids` (changed in place or deleted) again from the
    /// snapshot `conn` reads. A row the snapshot does not hold although
    /// its id was handed out in it is deleted (ids are never reused): it
    /// keeps no lines, so a search never asks for its pieces. A row newer
    /// than the snapshot keeps what the map has.
    pub(crate) fn patch(
        &mut self,
        conn: &Connection,
        ids: &[i64],
        check: &mut dyn FnMut() -> HistoryResult<()>,
    ) -> HistoryResult<Result<(), TooBig>> {
        if ids.is_empty() {
            return Ok(Ok(()));
        }
        let handed_out: i64 = conn
            .prepare_cached("SELECT seq FROM sqlite_sequence WHERE name = 'entries'")?
            .query_row([], |r| r.get::<_, Option<i64>>(0))
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                e => Err(e),
            })?
            .unwrap_or(0);
        let mut stmt = conn.prepare_cached(ROW)?;
        let mut scratch = Vec::new();
        for &id in ids {
            check()?;
            if self.rows.binary_search(&id).is_err() {
                continue;
            }
            let mut found = stmt.query([id])?;
            let Some(row) = found.next()? else {
                if id <= handed_out {
                    self.patched.insert(id, (Box::default(), 0));
                }
                continue;
            };
            let Ok(request) = heads_of(row, &mut scratch)? else {
                return Ok(Err(TooBig));
            };
            self.patched
                .insert(id, (scratch.clone().into_boxed_slice(), request));
        }
        if self.patched.len() > MAX_PATCHED {
            return Ok(self.fold());
        }
        Ok(Ok(()))
    }

    /// Folds the patched rows into the arrays.
    fn fold(&mut self) -> Result<(), TooBig> {
        let mut lines = Vec::with_capacity(self.lines.len());
        let mut ends = Vec::with_capacity(self.ends.len());
        for at in 0..self.rows.len() {
            let (req, resp) = self.heads_at(at);
            if lines.len() + req.len() + resp.len() > MAX_LINES {
                return Err(TooBig);
            }
            lines.extend_from_slice(req);
            let req_end = u32::try_from(lines.len()).map_err(|_| TooBig)?;
            lines.extend_from_slice(resp);
            let resp_end = u32::try_from(lines.len()).map_err(|_| TooBig)?;
            ends.extend([req_end, resp_end]);
        }
        self.lines = lines;
        self.ends = ends;
        self.patched.clear();
        Ok(())
    }
}

/// The header-line ids of `row`'s request then response (columns: id,
/// request recipe, response recipe, request length, response length) into
/// `out`; returns how many are the request's, or [`TooBig`] when an id
/// does not fit 32 bits. A recipe that does not decode, within the cap its
/// recorded length gives, is damage, as it is for a read.
fn heads_of(row: &Row<'_>, out: &mut Vec<u32>) -> HistoryResult<Result<usize, TooBig>> {
    out.clear();
    let cap = |len: Option<i64>| {
        MAX_RECIPE_PIECES.min(len.and_then(|l| usize::try_from(l).ok()).unwrap_or(0))
    };
    let mut ids = Vec::new();
    let request = opt_blob(row, 1)?.ok_or_else(|| damaged("a stored recipe is missing"))?;
    let req = decode_recipe_head(request, cap(row.get(3)?), &mut ids)
        .map_err(|_| damaged("a stored recipe does not decode"))?;
    if let Some(response) = opt_blob(row, 2)? {
        decode_recipe_head(response, cap(row.get(4)?), &mut ids)
            .map_err(|_| damaged("a stored recipe does not decode"))?;
    }
    for id in ids {
        match u32::try_from(id) {
            Ok(id) => out.push(id),
            Err(_) => return Ok(Err(TooBig)),
        }
    }
    Ok(Ok(req))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    /// The arrays and the patches give each row its own lines.
    #[test]
    fn rows_read_back_their_lines_before_and_after_folding() {
        let mut m = HeadMap::default();
        for (id, req, resp) in [
            (1i64, vec![1u32, 2], vec![3u32]),
            (4, vec![], vec![5, 6]),
            (9, vec![7], vec![]),
        ] {
            m.lines.extend_from_slice(&req);
            let r = m.lines.len() as u32;
            m.lines.extend_from_slice(&resp);
            m.ends.extend([r, m.lines.len() as u32]);
            m.rows.push(id);
        }
        let want = |m: &HeadMap| -> Vec<(Vec<u32>, Vec<u32>)> {
            (0..m.len())
                .map(|at| {
                    let (a, b) = m.heads_at(at);
                    (a.to_vec(), b.to_vec())
                })
                .collect()
        };
        assert_eq!(
            want(&m),
            vec![
                (vec![1, 2], vec![3]),
                (vec![], vec![5, 6]),
                (vec![7], vec![])
            ]
        );
        m.patched.insert(4, (vec![8, 9, 10].into_boxed_slice(), 1));
        let patched = want(&m);
        assert_eq!(patched[1], (vec![8], vec![9, 10]));
        m.fold().unwrap();
        assert!(m.patched.is_empty());
        assert_eq!(want(&m), patched);
        assert_eq!(m.heads_at(99), (&[][..], &[][..]));
    }

    /// The odd sides are worked out for new rows and patched ones; a row
    /// not settled yet counts as odd on both sides (read on its text).
    #[test]
    fn odd_sides_follow_new_and_patched_rows() {
        let mut m = HeadMap::default();
        for (id, req, resp) in [(1i64, vec![1u32, 2], vec![3u32]), (4, vec![5], vec![6])] {
            m.lines.extend_from_slice(&req);
            let r = m.lines.len() as u32;
            m.lines.extend_from_slice(&resp);
            m.ends.extend([r, m.lines.len() as u32]);
            m.rows.push(id);
        }
        assert_eq!(m.odd_sides_at(0), 0b11, "not settled yet");
        let judge = |_: &OddLines, head: &[u64]| head.contains(&3) || head.contains(&9);
        m.settle_odd(0, &[], judge);
        assert_eq!((m.odd_sides_at(0), m.odd_sides_at(1)), (0b10, 0));
        m.patched.insert(4, (vec![9, 6].into_boxed_slice(), 1));
        m.settle_odd(2, &[4], judge);
        assert_eq!((m.odd_sides_at(0), m.odd_sides_at(1)), (0b10, 0b01));
    }
}
