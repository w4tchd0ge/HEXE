//! Substring search over recipes, without reassembling messages.
//!
//! **Semantics.** A message matches a needle exactly when today's body
//! search says so: [`find_ci`] (ASCII case-insensitive byte substring, the
//! rule behind the store's `hexe_icontains`) finds the needle in the
//! message's concatenated bytes. The pieces give the same answer:
//!
//! 1. **Inside a piece.** Each distinct piece is scanned once
//!    ([`Needle::scan`]), whatever the number of messages that share it.
//!    The scan is a pure function of the needle and the piece, so it runs
//!    on worker threads ([`super::parallel`]).
//! 2. **Across seams.** The same scan also records, as three bit masks
//!    over the needle's prefix lengths `j = 1..n-1`, how a match can
//!    cross the piece's edges:
//!    - *tail*: the piece ends with the needle's first `j` bytes;
//!    - *head*: the piece starts with the needle's bytes from `j` on;
//!    - *mid* (pieces shorter than the needle only): the whole piece
//!      equals the needle's bytes `j..j + len`.
//!
//!    A recipe is then walked with one word of state, the set of needle
//!    prefixes that end exactly at the current seam: a match crosses into
//!    a piece when `state & head != 0`, and the state after the piece is
//!    `((state & mid) << len) | tail`. No piece is read again and nothing
//!    is cached per seam: a seam costs a few machine operations.
//!
//! **Why this is complete.** A match that lies in no single piece starts
//!    in some piece `A` (so `A` ends with a needle prefix: *tail*), covers
//!    zero or more whole pieces (each equal to the next needle bytes:
//!    *mid*), and ends in a piece that starts with the rest (*head*).
//!
//! **Long needles.** The masks are 64 bits wide, so the pieces are
//! searched with a *probe* of at most [`PROBE_MAX`] bytes: the needle
//! itself, or for a longer needle one slice of it. Every message that
//! contains the needle contains the probe, so the probe's matches are
//! candidates; each candidate is reassembled and checked with the whole
//! needle (the result is remembered per recipe).
//!
//! **Heads first.** [`RowSearch`] evaluates rows (request recipe plus
//! response recipe, matching when either does) in two passes: the head
//! lines first, the bodies only for rows the heads did not decide.
//!
//! **Empty needle.** `find_ci(h, b"")` is `Some(0)` for every `h`, and the
//! query path drops an empty search text (no condition, every row
//! matches); so an empty needle matches every recipe, including an empty
//! one, and scans nothing.
//!
//! **Keys.** The searcher is generic over the piece key: the content id
//! ([`PieceId`]) or anything that names a piece one-to-one, such as a row
//! id. Two different keys may name equal bytes; one key must never name
//! different bytes within one searcher's lifetime.
//!
//! **Memory.** A searcher remembers about 40 bytes plus the key per
//! distinct piece, for at most [`DEFAULT_MAX_PIECES`] pieces (or the
//! number given to [`PieceSearcher::with_limits`]). Pieces beyond that are
//! scanned each time a recipe names them (through the look-up): slower,
//! equally correct. Remembered candidate checks hold at most
//! [`VERIFY_CACHE_KEYS`] keys.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::ops::Range;
use std::sync::Arc;

use aho_corasick::AhoCorasick;

use super::codec::{unpack, Codec, CodecError};
use super::recipe::PieceId;

/// Longest probe: the pieces are searched with at most this many needle
/// bytes (the seam masks are one 64-bit word).
pub const PROBE_MAX: usize = 64;

/// Most distinct pieces a searcher remembers by default (about 100 MiB
/// with 8-byte keys, 200 MiB with content ids).
pub const DEFAULT_MAX_PIECES: usize = 2_000_000;

/// Most piece keys held by the memory of candidate checks (long needles).
/// Once it is full, further candidates are checked each time they are met.
pub const VERIFY_CACHE_KEYS: usize = 1 << 20;

/// Undecided rows after which a row search stops listing the body pieces
/// it needs when more than a quarter of the rows are undecided.
const WANTED_MIN_ROWS: u64 = 64;

/// ASCII case-insensitive substring search: the store's search rule
/// (`history`'s `find_ci`, behind `hexe_icontains`). An empty needle is
/// found at 0. The reference every faster path here is tested against.
pub fn find_ci(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    crate::history::find_ci(haystack, needle)
}

/// An automaton for one pattern under the rule of [`find_ci`]: ASCII
/// letters match in either case, every other byte exactly.
fn finder(pattern: &[u8]) -> Option<AhoCorasick> {
    if pattern.is_empty() {
        return None;
    }
    AhoCorasick::builder()
        .ascii_case_insensitive(true)
        .build([pattern])
        .ok()
}

/// A needle prepared for scanning pieces. Immutable: share it between
/// worker threads.
#[derive(Debug, Clone)]
pub struct Needle {
    full: Vec<u8>,
    /// The slice of `full` the pieces are searched with.
    probe: Range<usize>,
    /// Per byte value: the probe positions it matches (bit `i` = probe
    /// byte `i`).
    fwd: Box<[u64; 256]>,
    /// The same for the reversed probe.
    rev: Box<[u64; 256]>,
    probe_finder: Option<AhoCorasick>,
    full_finder: Option<AhoCorasick>,
}

/// The slice of a long needle to probe with: of the windows of
/// [`PROBE_MAX`] bytes, the one with the most distinct bytes (a slice of
/// one repeated byte would make nearly every piece a candidate).
fn probe_range(needle: &[u8]) -> Range<usize> {
    if needle.len() <= PROBE_MAX {
        return 0..needle.len();
    }
    let mut best = (0usize, 0usize);
    let mut start = 0;
    while start + PROBE_MAX <= needle.len() {
        let mut seen = [false; 256];
        let mut distinct = 0;
        for b in needle.get(start..start + PROBE_MAX).unwrap_or_default() {
            if let Some(slot) = seen.get_mut(usize::from(b.to_ascii_lowercase())) {
                distinct += usize::from(!*slot);
                *slot = true;
            }
        }
        if distinct > best.0 {
            best = (distinct, start);
        }
        start += PROBE_MAX / 4;
    }
    best.1..best.1 + PROBE_MAX
}

impl Needle {
    /// Prepares `needle`.
    pub fn new(needle: &[u8]) -> Self {
        Self::build(needle, true)
    }

    /// Prepares `needle` to be searched with [`find_ci`] itself instead of
    /// the automaton: the reference scan, for tests and measurements.
    pub fn plain(needle: &[u8]) -> Self {
        Self::build(needle, false)
    }

    fn build(needle: &[u8], automaton: bool) -> Self {
        let probe = probe_range(needle);
        let bytes = needle.get(probe.clone()).unwrap_or_default();
        let n = bytes.len();
        let mut fwd = Box::new([0u64; 256]);
        let mut rev = Box::new([0u64; 256]);
        for (i, &b) in bytes.iter().enumerate() {
            let other = if b.is_ascii_alphabetic() { b ^ 0x20 } else { b };
            for c in [b, other] {
                if let Some(slot) = fwd.get_mut(usize::from(c)) {
                    *slot |= 1 << i;
                }
                if let Some(slot) = rev.get_mut(usize::from(c)) {
                    *slot |= 1 << (n - 1 - i);
                }
            }
        }
        let long = probe.len() < needle.len();
        Self {
            probe_finder: automaton.then(|| finder(bytes)).flatten(),
            full_finder: (automaton && long).then(|| finder(needle)).flatten(),
            full: needle.to_vec(),
            probe,
            fwd,
            rev,
        }
    }

    /// The whole needle.
    pub fn bytes(&self) -> &[u8] {
        &self.full
    }

    /// The bytes the pieces are searched with: the needle, or a slice of a
    /// needle longer than [`PROBE_MAX`].
    pub fn probe(&self) -> &[u8] {
        self.full.get(self.probe.clone()).unwrap_or_default()
    }

    /// True when the probe is only a slice of the needle, so its matches
    /// are candidates to be checked with the whole needle.
    pub fn is_prefiltered(&self) -> bool {
        self.probe.len() < self.full.len()
    }

    /// Where the probe first occurs in `haystack` (the rule of
    /// [`find_ci`]).
    pub fn find_probe(&self, haystack: &[u8]) -> Option<usize> {
        match &self.probe_finder {
            Some(ac) => ac.find(haystack).map(|m| m.start()),
            None => find_ci(haystack, self.probe()),
        }
    }

    /// Where the whole needle first occurs in `haystack` (the rule of
    /// [`find_ci`]).
    pub fn find(&self, haystack: &[u8]) -> Option<usize> {
        if !self.is_prefiltered() {
            return self.find_probe(haystack);
        }
        match &self.full_finder {
            Some(ac) => ac.find(haystack).map(|m| m.start()),
            None => find_ci(haystack, &self.full),
        }
    }

    /// Scans one piece: everything a [`PieceSearcher`] needs to know about
    /// it. A pure function of the needle and the bytes.
    pub fn scan(&self, piece: &[u8]) -> PieceScan {
        let probe = self.probe();
        let (n, len) = (probe.len(), piece.len());
        let mut out = PieceScan {
            len,
            ..PieceScan::default()
        };
        if n == 0 {
            out.contains = true;
            return out;
        }
        if len >= n {
            if let Some(at) = self.find_probe(piece) {
                out.contains = true;
                out.scanned = at + n;
                return out;
            }
            out.scanned = len;
        }
        if n < 2 {
            // A one-byte needle cannot cross a seam.
            return out;
        }
        // The edges matter for `n - 1` bytes at most.
        let m = len.min(n - 1);
        // Tail: run the probe (Shift-And) over the last `m` bytes; bit `i`
        // of the state says the first `i + 1` probe bytes end here.
        let mut d = 0u64;
        for &c in piece.get(len - m..).unwrap_or_default() {
            d = ((d << 1) | 1) & self.fwd.get(usize::from(c)).copied().unwrap_or(0);
        }
        out.tail = d << 1;
        // Head: the reversed probe over the first `m` bytes, backwards;
        // bit `i` says the last `i + 1` probe bytes start the piece, which
        // is prefix length `n - 1 - i`.
        let mut d = 0u64;
        for &c in piece.get(..m).unwrap_or_default().iter().rev() {
            d = ((d << 1) | 1) & self.rev.get(usize::from(c)).copied().unwrap_or(0);
        }
        out.head = d.reverse_bits() >> (64 - n);
        // Mid: a piece short enough to lie strictly inside a match.
        if len == 0 {
            out.mid = (u64::MAX >> (64 - n)) & !1;
        } else if len + 2 <= n {
            for j in 1..n - len {
                let same = probe
                    .get(j..j + len)
                    .is_some_and(|part| part.eq_ignore_ascii_case(piece));
                out.mid |= u64::from(same) << j;
            }
        }
        out
    }

    /// Decodes a stored piece (at most `cap` bytes) and scans it.
    pub fn scan_stored(
        &self,
        stored: &[u8],
        codec: Codec,
        cap: usize,
    ) -> Result<PieceScan, CodecError> {
        Ok(self.scan(&unpack(stored, codec, cap)?))
    }
}

/// What one needle finds in one piece (see the module text).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PieceScan {
    /// The piece's length.
    pub len: usize,
    /// The probe occurs inside the piece.
    pub contains: bool,
    /// Bytes the scan had to look at (up to the end of the first match, or
    /// the whole piece; nothing when the piece is shorter than the probe).
    pub scanned: usize,
    tail: u64,
    head: u64,
    mid: u64,
}

/// Work counters of a [`PieceSearcher`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SearchStats {
    /// Pieces scanned (each remembered piece once).
    pub pieces_scanned: u64,
    /// Bytes looked at, in pieces and in candidate checks together.
    pub bytes_scanned: u64,
    /// Seams reached with a partial match pending.
    pub seams_checked: u64,
    /// Candidates of a long needle checked with the whole needle.
    pub verified: u64,
    /// Bytes reassembled for those checks (part of `bytes_scanned`).
    pub verify_bytes: u64,
    /// Recipes (or head parts) decided.
    pub recipes: u64,
}

/// One needle searched over many recipes: remembers what the needle finds
/// in each piece and counts the work done.
#[derive(Debug)]
pub struct PieceSearcher<K = PieceId> {
    needle: Arc<Needle>,
    pieces: HashMap<K, PieceScan>,
    max_pieces: usize,
    verified: HashMap<Box<[K]>, bool>,
    /// Keys held by `verified`, against [`VERIFY_CACHE_KEYS`].
    verified_keys: usize,
    max_verified_keys: usize,
    stats: SearchStats,
    buf: Vec<u8>,
}

impl<K: Copy + Eq + Hash> PieceSearcher<K> {
    /// A searcher for `needle` that remembers nothing yet.
    pub fn new(needle: &[u8]) -> Self {
        Self::with_needle(Arc::new(Needle::new(needle)))
    }

    /// A searcher for a prepared needle.
    pub fn with_needle(needle: Arc<Needle>) -> Self {
        Self {
            needle,
            pieces: HashMap::new(),
            max_pieces: DEFAULT_MAX_PIECES,
            verified: HashMap::new(),
            verified_keys: 0,
            max_verified_keys: VERIFY_CACHE_KEYS,
            stats: SearchStats::default(),
            buf: Vec::new(),
        }
    }

    /// Sets the memory bounds: the most pieces remembered and the most
    /// keys held by remembered candidate checks.
    #[must_use]
    pub fn with_limits(mut self, max_pieces: usize, max_verified_keys: usize) -> Self {
        self.max_pieces = max_pieces;
        self.max_verified_keys = max_verified_keys;
        self
    }

    /// The prepared needle, to scan pieces elsewhere (worker threads) and
    /// hand the results to [`Self::observe_scanned`].
    pub fn needle(&self) -> &Arc<Needle> {
        &self.needle
    }

    /// The work done so far.
    pub const fn stats(&self) -> SearchStats {
        self.stats
    }

    /// True when the piece `key` is remembered.
    pub fn knows(&self, key: &K) -> bool {
        self.pieces.contains_key(key)
    }

    /// Scans the piece `key` (once: a known key is answered from memory
    /// and `bytes` is not read) and says whether the probe occurs inside
    /// it. Feeding every piece here first, in storage order, turns
    /// [`Self::recipe_matches`] into look-ups.
    pub fn observe(&mut self, key: K, bytes: &[u8]) -> bool {
        if let Some(known) = self.pieces.get(&key) {
            return known.contains;
        }
        let scan = self.needle.scan(bytes);
        self.observe_scanned(key, scan);
        scan.contains
    }

    /// Takes the result of [`Needle::scan`] for the piece `key`, made
    /// with this searcher's needle. A known key is left as it is; beyond
    /// the piece limit the result is counted but not remembered.
    pub fn observe_scanned(&mut self, key: K, scan: PieceScan) {
        if self.pieces.contains_key(&key) {
            return;
        }
        self.stats.pieces_scanned += 1;
        self.stats.bytes_scanned += scan.scanned as u64;
        if self.pieces.len() < self.max_pieces {
            self.pieces.insert(key, scan);
        }
    }

    /// Decides whether the concatenation of the pieces in `recipe`
    /// contains the needle (see the module text). `lookup` returns a
    /// piece's raw bytes; it is called for pieces that are not remembered
    /// and, for a needle longer than [`PROBE_MAX`], for every piece of a
    /// candidate recipe. Its error is passed through.
    pub fn recipe_matches<'a, E>(
        &mut self,
        recipe: &[K],
        mut lookup: impl FnMut(K) -> Result<Cow<'a, [u8]>, E>,
    ) -> Result<bool, E> {
        self.stats.recipes += 1;
        if self.needle.bytes().is_empty() {
            return Ok(true);
        }
        if !self.probe_matches(recipe, &mut lookup)? {
            return Ok(false);
        }
        if !self.needle.is_prefiltered() {
            return Ok(true);
        }
        self.verify(recipe, &mut lookup)
    }

    /// Walks `recipe` with the probe: inside each piece and across seams.
    fn probe_matches<'a, E>(
        &mut self,
        recipe: &[K],
        lookup: &mut impl FnMut(K) -> Result<Cow<'a, [u8]>, E>,
    ) -> Result<bool, E> {
        // The needle prefixes (by length, as bits) that end at the seam
        // before the current piece.
        let mut state = 0u64;
        for &key in recipe {
            let piece = match self.pieces.get(&key) {
                Some(known) => *known,
                None => {
                    let scan = self.needle.scan(&lookup(key)?);
                    self.observe_scanned(key, scan);
                    scan
                }
            };
            if piece.contains {
                return Ok(true);
            }
            if state != 0 {
                self.stats.seams_checked += 1;
                if state & piece.head != 0 {
                    return Ok(true);
                }
            }
            // `mid` is only set for pieces at least two bytes shorter than
            // the probe, and only at bits that stay inside the word.
            let through = match u32::try_from(piece.len) {
                Ok(len) if piece.mid != 0 => (state & piece.mid).checked_shl(len).unwrap_or(0),
                _ => 0,
            };
            state = through | piece.tail;
        }
        Ok(false)
    }

    /// Checks a candidate of a long needle: reassembles `recipe` and looks
    /// for the whole needle.
    fn verify<'a, E>(
        &mut self,
        recipe: &[K],
        lookup: &mut impl FnMut(K) -> Result<Cow<'a, [u8]>, E>,
    ) -> Result<bool, E> {
        if let Some(&known) = self.verified.get(recipe) {
            return Ok(known);
        }
        self.buf.clear();
        for &key in recipe {
            self.buf.extend_from_slice(&lookup(key)?);
        }
        let hit = self.needle.find(&self.buf).is_some();
        self.stats.verified += 1;
        self.stats.verify_bytes += self.buf.len() as u64;
        self.stats.bytes_scanned += self.buf.len() as u64;
        // Do not keep a large buffer between candidates.
        self.buf = Vec::new();
        if self.verified_keys + recipe.len() <= self.max_verified_keys {
            self.verified_keys += recipe.len();
            self.verified.insert(recipe.into(), hit);
        }
        Ok(hit)
    }
}

/// A recipe as a row search needs it: the piece keys in order and how many
/// of them, from the start, are head lines.
#[derive(Debug, Clone, Copy)]
pub struct RecipeRef<'a, K> {
    /// The piece keys, head lines first.
    pub keys: &'a [K],
    /// How many leading keys are head-line pieces.
    pub head: usize,
}

impl<'a, K> RecipeRef<'a, K> {
    /// A recipe whose first `head` keys are head lines.
    pub const fn new(keys: &'a [K], head: usize) -> Self {
        Self { keys, head }
    }

    /// The head-line part.
    fn head_part(&self) -> &'a [K] {
        self.keys.get(..self.head).unwrap_or(self.keys)
    }

    /// The body part.
    fn body_part(&self) -> &'a [K] {
        self.keys.get(self.head..).unwrap_or_default()
    }
}

/// One needle searched over rows in two passes, heads first.
///
/// A row is a request recipe and an optional response recipe; it matches
/// when either contains the needle (the store's `OR`).
///
/// 1. Feed the head-line pieces to [`Self::searcher`] (an optimisation: a
///    piece that was not fed is fetched through the look-up), then call
///    [`Self::head_pass`] for every row. It decides each row whose head
///    lines alone contain the needle.
/// 2. If [`Self::undecided`] is not zero, feed the body pieces
///    ([`Self::take_wanted`] names the ones still needed, when that is
///    known), then call [`Self::body_pass`] for every row again: it
///    answers decided rows from memory and evaluates the others whole.
///
/// The rows of the result are those for which either pass returned true.
#[derive(Debug)]
pub struct RowSearch<K = PieceId, R = i64> {
    searcher: PieceSearcher<K>,
    decided: HashSet<R>,
    rows: u64,
    undecided: u64,
    /// Body pieces of undecided rows; `None` once listing them stopped
    /// paying or there were too many (then: all of them).
    wanted: Option<HashSet<K>>,
    max_wanted: usize,
}

impl<K: Copy + Eq + Hash, R: Copy + Eq + Hash> RowSearch<K, R> {
    /// A row search for `needle`.
    pub fn new(needle: &[u8]) -> Self {
        Self::with_searcher(PieceSearcher::new(needle))
    }

    /// A row search over a searcher made elsewhere (limits, needle).
    pub fn with_searcher(searcher: PieceSearcher<K>) -> Self {
        Self {
            max_wanted: searcher.max_pieces,
            searcher,
            decided: HashSet::new(),
            rows: 0,
            undecided: 0,
            wanted: Some(HashSet::new()),
        }
    }

    /// The piece searcher, to feed pieces to.
    pub fn searcher(&mut self) -> &mut PieceSearcher<K> {
        &mut self.searcher
    }

    /// The work done so far.
    pub const fn stats(&self) -> SearchStats {
        self.searcher.stats
    }

    /// Rows the head pass left undecided.
    pub const fn undecided(&self) -> u64 {
        self.undecided
    }

    /// Pass 1 for one row: true when its head lines alone contain the
    /// needle (the row matches and is not looked at again).
    pub fn head_pass<'a, E>(
        &mut self,
        row: R,
        request: RecipeRef<'_, K>,
        response: Option<RecipeRef<'_, K>>,
        mut lookup: impl FnMut(K) -> Result<Cow<'a, [u8]>, E>,
    ) -> Result<bool, E> {
        let mut hit = self
            .searcher
            .recipe_matches(request.head_part(), &mut lookup)?;
        if let (false, Some(response)) = (hit, response) {
            hit = self
                .searcher
                .recipe_matches(response.head_part(), &mut lookup)?;
        }
        self.rows += 1;
        if hit {
            self.decided.insert(row);
            return Ok(true);
        }
        self.undecided += 1;
        // When a large share of the rows stays undecided, nearly every
        // body piece is needed: listing them would cost more than it saves.
        if self.undecided >= WANTED_MIN_ROWS && self.undecided.saturating_mul(4) > self.rows {
            self.wanted = None;
        }
        let bodies = [Some(request), response];
        for key in bodies.iter().flatten().flat_map(|r| r.body_part()) {
            let Some(wanted) = &mut self.wanted else {
                break;
            };
            if wanted.len() >= self.max_wanted {
                self.wanted = None;
            } else {
                wanted.insert(*key);
            }
        }
        Ok(false)
    }

    /// The body pieces pass 2 needs: `Some(keys)` when they were listed
    /// (feed those; some may be known already), `None` when most rows are
    /// undecided or there were too many keys (feed every body piece). Call
    /// it once, after the head pass.
    pub fn take_wanted(&mut self) -> Option<HashSet<K>> {
        self.wanted.replace(HashSet::new())
    }

    /// Pass 2 for one row: true when the row matches (decided in pass 1,
    /// or its request or response contains the needle).
    pub fn body_pass<'a, E>(
        &mut self,
        row: R,
        request: RecipeRef<'_, K>,
        response: Option<RecipeRef<'_, K>>,
        mut lookup: impl FnMut(K) -> Result<Cow<'a, [u8]>, E>,
    ) -> Result<bool, E> {
        if self.decided.contains(&row) {
            return Ok(true);
        }
        if self.searcher.recipe_matches(request.keys, &mut lookup)? {
            return Ok(true);
        }
        match response {
            Some(response) => self.searcher.recipe_matches(response.keys, &mut lookup),
            None => Ok(false),
        }
    }
}
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::convert::Infallible;

    use proptest::prelude::*;

    use super::*;

    /// Cuts `whole` at `cuts` (sorted offsets) into pieces.
    fn cut_at<'a>(whole: &'a [u8], cuts: &[usize]) -> Vec<&'a [u8]> {
        let mut out = Vec::new();
        let mut at = 0;
        for &c in cuts {
            let c = c.min(whole.len());
            if c > at {
                out.push(whole.get(at..c).unwrap());
                at = c;
            }
        }
        if at < whole.len() {
            out.push(whole.get(at..).unwrap());
        }
        out
    }

    /// Searches one message cut into `pieces`, keyed by content id.
    fn piece_search(needle: &[u8], pieces: &[&[u8]]) -> (bool, SearchStats) {
        let store: HashMap<PieceId, &[u8]> = pieces.iter().map(|p| (PieceId::of(p), *p)).collect();
        let recipe: Vec<PieceId> = pieces.iter().map(|p| PieceId::of(p)).collect();
        let mut s = PieceSearcher::new(needle);
        let hit = s
            .recipe_matches(&recipe, |id| {
                Ok::<_, Infallible>(Cow::Borrowed(*store.get(&id).unwrap()))
            })
            .unwrap();
        (hit, s.stats())
    }

    fn agrees(whole: &[u8], cuts: &[usize], needle: &[u8]) {
        let pieces = cut_at(whole, cuts);
        let want = find_ci(whole, needle).is_some();
        assert_eq!(
            piece_search(needle, &pieces).0,
            want,
            "needle {needle:?} in {whole:?} cut at {cuts:?}"
        );
    }

    #[test]
    fn inside_a_piece_and_across_a_seam() {
        let whole = b"GET /admin HTTP/1.1\r\nHost: Example.test\r\n\r\n";
        for cuts in [&[][..], &[21], &[8, 21], &[5, 6, 7, 8, 9, 10], &[1, 2, 3]] {
            for needle in [
                &b"/admin"[..],
                b"ADMIN",
                b"example.TEST",
                b"1.1\r\nhost",
                b"\r\n\r\n",
                b"absent",
                b"G",
                b"\n",
                b"x",
                b"GET /admin HTTP/1.1\r\nHost: Example.test\r\n\r\n",
                b"GET /admin HTTP/1.1\r\nHost: Example.test\r\n\r\n!",
            ] {
                agrees(whole, cuts, needle);
            }
        }
    }

    #[test]
    fn a_needle_longer_than_every_piece_spans_many_seams() {
        let whole: Vec<u8> = (0..400u32).map(|i| b'a' + (i % 23) as u8).collect();
        // One-byte pieces everywhere.
        let ones: Vec<usize> = (1..400).collect();
        for len in [2, 3, 22, 23, 24, 63, 64, 65, 66, 127, 128, 200] {
            let needle = whole.get(100..100 + len).unwrap();
            agrees(&whole, &ones, needle);
            agrees(&whole, &ones, &needle.to_ascii_uppercase());
            // Short pieces between two long ones.
            agrees(&whole, &[150, 151, 152, 153, 154, 155], needle);
            let mut miss = needle.to_vec();
            miss[len / 2] = b'!';
            agrees(&whole, &ones, &miss);
            agrees(&whole, &[150, 151, 152, 153, 154, 155], &miss);
            // The change sits outside the probe of a long needle: the
            // probe matches, the check with the whole needle refuses.
            let mut edge = needle.to_vec();
            edge[len - 1] = b'!';
            agrees(&whole, &ones, &edge);
            agrees(&whole, &[120, 180, 181, 260], &edge);
        }
        assert!(Needle::new(whole.get(100..300).unwrap()).is_prefiltered());
        assert!(!Needle::new(whole.get(100..164).unwrap()).is_prefiltered());
    }

    #[test]
    fn the_empty_needle_matches_everything_and_scans_nothing() {
        assert_eq!(find_ci(b"abc", b""), Some(0));
        assert_eq!(find_ci(b"", b""), Some(0));
        let (hit, stats) = piece_search(b"", &[&b"abc"[..], b"def"]);
        assert!(hit);
        assert_eq!(stats.bytes_scanned, 0);
        // An empty recipe too (as an empty message does today).
        assert!(piece_search(b"", &[]).0);
        assert!(!piece_search(b"a", &[]).0);
        assert!(!piece_search(b"ab", &[&b"a"[..]]).0);
        assert!(piece_search(b"ab", &[&b"a"[..], b"b"]).0);
        assert!(piece_search(b"ab", &[&b"a"[..], b"", b"b"]).0);
        assert!(piece_search(b"abc", &[&b"a"[..], b"", b"b", b"", b"", b"c"]).0);
        assert!(!piece_search(b"abc", &[&b"a"[..], b"b", b"b", b"c"]).0);
    }

    #[test]
    fn pieces_are_scanned_once_and_fed_pieces_need_no_lookup() {
        let (a, b, c) = (
            &b"left piece ends he"[..],
            &b"re the right one"[..],
            &b"zz"[..],
        );
        let ids = [PieceId::of(a), PieceId::of(b), PieceId::of(c)];
        let store: HashMap<PieceId, &[u8]> = ids.iter().copied().zip([a, b, c]).collect();
        let lookup = |id| Ok::<_, Infallible>(Cow::Borrowed(*store.get(&id).unwrap()));
        let mut s = PieceSearcher::new(b"HERE");
        for _ in 0..50 {
            assert!(s.recipe_matches(&[ids[0], ids[1]], lookup).unwrap());
            assert!(!s.recipe_matches(&[ids[1], ids[0]], lookup).unwrap());
        }
        let stats = s.stats();
        assert_eq!(stats.pieces_scanned, 2);
        assert_eq!(stats.recipes, 100);
        assert_eq!(stats.verified, 0);
        // Observing ahead makes the look-up unnecessary.
        let mut s = PieceSearcher::new(b"here");
        for (id, bytes) in ids.iter().zip([a, b, c]) {
            s.observe(*id, bytes);
        }
        assert!(s.knows(&ids[2]));
        let never = |_| -> Result<Cow<'static, [u8]>, &'static str> { Err("looked up") };
        assert_eq!(s.recipe_matches(&[ids[2], ids[0], ids[1]], never), Ok(true));
        assert_eq!(
            s.recipe_matches(&[ids[1], ids[2], ids[0]], never),
            Ok(false)
        );
    }

    #[test]
    fn lookup_errors_pass_through() {
        let lookup = |k: u32| {
            if k == 2 {
                Err("gone")
            } else {
                Ok(Cow::Borrowed(&b"abc"[..]))
            }
        };
        let mut s = PieceSearcher::<u32>::new(b"needle");
        assert_eq!(s.recipe_matches(&[1, 2], lookup), Err("gone"));
        // From the check of a long needle's candidate too: every piece is
        // known, the probe matches, the reassembly fails.
        let long: Vec<u8> = (0..150u32).map(|i| b'a' + (i % 26) as u8).collect();
        let mut s = PieceSearcher::<u32>::new(&long);
        s.observe(1, long.get(..80).unwrap());
        s.observe(2, long.get(80..).unwrap());
        assert_eq!(s.recipe_matches(&[1, 2], lookup), Err("gone"));
        // And from both passes of a row search.
        let mut rows = RowSearch::<u32, i64>::new(b"needle");
        let recipe = RecipeRef::new(&[1, 2], 2);
        assert_eq!(rows.head_pass(7, recipe, None, lookup), Err("gone"));
        let recipe = RecipeRef::new(&[1, 2], 1);
        assert_eq!(rows.head_pass(7, recipe, None, lookup), Ok(false));
        assert_eq!(rows.body_pass(7, recipe, None, lookup), Err("gone"));
    }

    #[test]
    fn a_long_needle_is_probed_then_checked_once_per_recipe() {
        let mut state = 7u32;
        let text: Vec<u8> = (0..2000)
            .map(|_| {
                state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                b'a' + ((state >> 16) % 26) as u8
            })
            .collect();
        let needle = text.get(500..1100).unwrap();
        let prepared = Needle::new(needle);
        assert!(prepared.is_prefiltered());
        assert_eq!(prepared.probe().len(), PROBE_MAX);
        assert!(find_ci(needle, prepared.probe()).is_some());
        // A probe of one repeated byte is avoided when the needle has more.
        let mut dull = vec![b'a'; 300];
        dull.extend_from_slice(text.get(..80).unwrap());
        let probe = Needle::new(&dull);
        assert!(probe.probe().iter().any(|&b| b != b'a'));

        let pieces = cut_at(&text, &[300, 700, 705, 900, 1500]);
        let mut near = text.clone();
        near[1099] ^= 0x01;
        let near_pieces = cut_at(&near, &[300, 700, 705, 900, 1500]);
        let mut store: Vec<&[u8]> = pieces.clone();
        store.extend(&near_pieces);
        let lookup = |k: u32| Ok::<_, Infallible>(Cow::Borrowed(*store.get(k as usize).unwrap()));
        let hit: Vec<u32> = (0..6).collect();
        let miss: Vec<u32> = (6..12).collect();
        let mut s = PieceSearcher::<u32>::new(needle);
        for _ in 0..5 {
            assert!(s.recipe_matches(&hit, lookup).unwrap());
            assert!(!s.recipe_matches(&miss, lookup).unwrap(), "probe only");
            assert!(!s.recipe_matches(&[0], lookup).unwrap());
        }
        // Each candidate recipe once (the near miss is one unless the
        // probe happens to cover the changed byte).
        let checks = s.stats().verified;
        assert!((1..=2).contains(&checks), "{checks}");
        assert_eq!(s.stats().verify_bytes, checks * 2000);
        // With no room to remember checks, they are repeated: same answer.
        let mut s = PieceSearcher::<u32>::new(needle).with_limits(usize::MAX, 0);
        for _ in 0..5 {
            assert!(s.recipe_matches(&hit, lookup).unwrap());
            assert!(!s.recipe_matches(&miss, lookup).unwrap());
        }
        assert_eq!(s.stats().verified, 5 * checks);
    }

    #[test]
    fn beyond_the_piece_limit_pieces_are_scanned_again() {
        let pieces: [&[u8]; 4] = [b"alpha be", b"ta gam", b"ma del", b"ta"];
        let lookup = |k: u32| Ok::<_, Infallible>(Cow::Borrowed(*pieces.get(k as usize).unwrap()));
        for max in 0..6 {
            let mut s = PieceSearcher::<u32>::new(b"GAMMA").with_limits(max, 0);
            for k in 0..4u32 {
                s.observe(k, pieces[k as usize]);
            }
            assert_eq!(s.knows(&3), max >= 4);
            for _ in 0..3 {
                assert!(s.recipe_matches(&[0, 1, 2, 3], lookup).unwrap());
                assert!(!s.recipe_matches(&[0, 2, 1, 3], lookup).unwrap());
                assert!(!s.recipe_matches(&[3, 0], lookup).unwrap());
            }
            assert!(s.pieces.len() <= max);
        }
    }

    #[test]
    fn rows_are_decided_by_heads_first() {
        // Pieces 0..=2 are head lines, 3..=5 body pieces.
        let pieces: [&[u8]; 6] = [
            b"GET /a HTTP/1.1\r\n",
            b"Host: shop.test\r\n",
            b"\r\n",
            b"body with a mar",
            b"ker inside",
            b"plain body",
        ];
        let lookup = |k: u32| Ok::<_, Infallible>(Cow::Borrowed(*pieces.get(k as usize).unwrap()));
        let never = |_| -> Result<Cow<'static, [u8]>, &'static str> { Err("looked up") };
        let (with_marker, plain) = ([0u32, 1, 2, 3, 4], [0u32, 1, 2, 5]);
        let rows = [
            (1i64, &with_marker[..], Some(&plain[..])),
            (2, &plain[..], None),
            (3, &plain[..], Some(&with_marker[..])),
        ];
        let run = |needle: &[u8]| -> (Vec<i64>, u64, Option<Vec<u32>>) {
            let mut s = RowSearch::<u32, i64>::new(needle);
            for k in 0..3u32 {
                s.searcher().observe(k, pieces[k as usize]);
            }
            let mut first = Vec::new();
            for (id, req, resp) in rows {
                let resp = resp.map(|r| RecipeRef::new(r, 3));
                if s.head_pass(id, RecipeRef::new(req, 3), resp, never)
                    .unwrap()
                {
                    first.push(id);
                }
            }
            let undecided = s.undecided();
            let wanted = s.take_wanted().map(|w| {
                let mut w: Vec<u32> = w.into_iter().collect();
                w.sort_unstable();
                w
            });
            let mut all = Vec::new();
            for (id, req, resp) in rows {
                let resp = resp.map(|r| RecipeRef::new(r, 3));
                if s.body_pass(id, RecipeRef::new(req, 3), resp, lookup)
                    .unwrap()
                {
                    all.push(id);
                }
            }
            assert!(first.iter().all(|id| all.contains(id)));
            (all, undecided, wanted)
        };
        // In every head: decided in pass 1, no body piece wanted.
        assert_eq!(run(b"HOST: SHOP"), (vec![1, 2, 3], 0, Some(vec![])));
        // Across a seam between two head lines.
        assert_eq!(run(b"1.1\r\nhost"), (vec![1, 2, 3], 0, Some(vec![])));
        // In a body, across a seam: pass 2, which wants the body pieces.
        assert_eq!(run(b"a MARKER in"), (vec![1, 3], 3, Some(vec![3, 4, 5])));
        // Across the head/body seam: pass 2.
        assert_eq!(
            run(b"\r\n\r\nplain"),
            (vec![1, 2, 3], 3, Some(vec![3, 4, 5]))
        );
        assert_eq!(run(b"absent"), (vec![], 3, Some(vec![3, 4, 5])));
        assert_eq!(run(b""), (vec![1, 2, 3], 0, Some(vec![])));

        // Too many wanted pieces to list: `None` (feed them all).
        let searcher = PieceSearcher::<u32>::new(b"absent").with_limits(2, 0);
        let mut s = RowSearch::<u32, i64>::with_searcher(searcher);
        let req = RecipeRef::new(&with_marker, 3);
        assert!(!s.head_pass(1, req, None, lookup).unwrap());
        assert!(!s
            .head_pass(2, RecipeRef::new(&plain, 3), None, lookup)
            .unwrap());
        assert_eq!(s.take_wanted(), None);
        assert!(!s.body_pass(1, req, None, lookup).unwrap());
    }

    /// A haystack over a small alphabet (so matches are frequent), cut
    /// points (often dense: one-byte pieces), and a needle that is either
    /// arbitrary, or drawn from the haystack with its case flipped at
    /// random, sometimes with one byte changed, sometimes longer than the
    /// haystack.
    fn case() -> impl Strategy<Value = (Vec<u8>, Vec<usize>, Vec<u8>)> {
        let hay = proptest::collection::vec(
            prop_oneof![
                8 => prop_oneof![Just(b'a'), Just(b'B'), Just(b'c'), Just(b'-')],
                1 => proptest::num::u8::ANY,
            ],
            0..300,
        );
        hay.prop_flat_map(|hay| {
            let n = hay.len();
            let cuts = prop_oneof![
                proptest::collection::vec(0..=n, 0..12),
                proptest::collection::vec(0..=n, 0..200),
                Just((0..=n).collect::<Vec<_>>()),
            ]
            .prop_map(|mut c| {
                c.sort_unstable();
                c
            });
            let drawn = (
                0..=n,
                0..=n,
                proptest::collection::vec(any::<bool>(), 0..=n),
                any::<Option<(prop::sample::Index, u8)>>(),
            )
                .prop_map({
                    let hay = hay.clone();
                    move |(a, b, flips, change)| {
                        let (lo, hi) = (a.min(b), a.max(b));
                        let mut needle = hay.get(lo..hi).unwrap().to_vec();
                        for (byte, flip) in needle.iter_mut().zip(flips) {
                            if flip {
                                *byte = if byte.is_ascii_lowercase() {
                                    byte.to_ascii_uppercase()
                                } else {
                                    byte.to_ascii_lowercase()
                                };
                            }
                        }
                        if let (Some((at, to)), false) = (change, needle.is_empty()) {
                            let i = at.index(needle.len());
                            needle[i] = to;
                        }
                        needle
                    }
                });
            let longer = proptest::collection::vec(any::<u8>(), 0..8).prop_map({
                let hay = hay.clone();
                move |extra| [hay.as_slice(), extra.as_slice()].concat()
            });
            let needle = prop_oneof![
                6 => drawn,
                1 => longer,
                2 => proptest::collection::vec(
                    prop_oneof![Just(b'A'), Just(b'b'), Just(b'C'), Just(b'-')], 0..6),
            ];
            (Just(hay), cuts, needle)
        })
    }

    /// Flips the case of the bytes of `needle` chosen by `flips`.
    fn flip_case(needle: &mut [u8], flips: &[bool]) {
        for (byte, flip) in needle.iter_mut().zip(flips) {
            if *flip {
                *byte = if byte.is_ascii_lowercase() {
                    byte.to_ascii_uppercase()
                } else {
                    byte.to_ascii_lowercase()
                };
            }
        }
    }

    #[test]
    fn non_ascii_bytes_are_compared_exactly() {
        // 0xC0/0xE0 and 0xD7/0xF7 differ by the ASCII case bit; `[`/`{`
        // and `@`/`` ` `` do too. None of them folds.
        for (a, b) in [(0xC0u8, 0xE0u8), (0xD7, 0xF7), (b'[', b'{'), (b'@', b'`')] {
            for needle in [vec![a], vec![b'x', a], vec![a, b'x', a]] {
                let mut hay = b"..x".to_vec();
                hay.extend_from_slice(&needle);
                let other: Vec<u8> = needle.iter().map(|&c| if c == a { b } else { c }).collect();
                for n in [Needle::new(&needle), Needle::plain(&needle)] {
                    assert_eq!(n.find(&hay), find_ci(&hay, &needle));
                    assert!(n.find(&hay).is_some());
                }
                for n in [Needle::new(&other), Needle::plain(&other)] {
                    assert_eq!(n.find(&hay), None, "{other:?} in {hay:?}");
                }
                agrees(&hay, &[1, 2, 3, 4, 5], &other);
                agrees(&hay, &[1, 2, 3, 4, 5], &needle);
            }
        }
        assert_eq!(Needle::new(b"K").find("\u{212A}".as_bytes()), None);
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(600))]

        #[test]
        fn piece_search_equals_plain_search((hay, cuts, needle) in case()) {
            let pieces = cut_at(&hay, &cuts);
            let want = find_ci(&hay, &needle).is_some();
            prop_assert_eq!(piece_search(&needle, &pieces).0, want);
        }

        /// The automaton and the reference agree, on any bytes: where the
        /// needle is found and what a piece scan records.
        #[test]
        fn the_automaton_equals_find_ci(
            (hay, _, drawn) in case(),
            raw_hay in proptest::collection::vec(any::<u8>(), 0..200),
            raw_needle in proptest::collection::vec(any::<u8>(), 0..4),
        ) {
            for (hay, needle) in [(&hay, &drawn), (&raw_hay, &raw_needle), (&raw_hay, &drawn)] {
                let (fast, plain) = (Needle::new(needle), Needle::plain(needle));
                prop_assert_eq!(fast.find(hay), find_ci(hay, needle));
                prop_assert_eq!(plain.find(hay), find_ci(hay, needle));
                prop_assert_eq!(fast.find_probe(hay), find_ci(hay, fast.probe()));
                prop_assert_eq!(fast.scan(hay), plain.scan(hay));
            }
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(200))]

        /// Many recipes over one small pool of pieces, searched with one
        /// warm searcher in two orders: the matching set equals the plain
        /// scan of every reassembled message. Also with too little room
        /// to remember every piece.
        #[test]
        fn shared_pieces_and_warm_caches_change_nothing(
            pool in proptest::collection::vec(
                proptest::collection::vec(
                    prop_oneof![Just(b'a'), Just(b'B'), Just(b'c')], 0..7),
                1..10),
            recipes in proptest::collection::vec(
                proptest::collection::vec(any::<prop::sample::Index>(), 0..12), 1..14),
            needle in proptest::collection::vec(
                prop_oneof![Just(b'A'), Just(b'b'), Just(b'c')], 0..9),
            preload in any::<bool>(),
            max_pieces in prop_oneof![Just(usize::MAX), 0usize..10],
        ) {
            let recipes: Vec<Vec<u32>> = recipes
                .iter()
                .map(|r| r.iter().map(|i| i.index(pool.len()) as u32).collect())
                .collect();
            let lookup = |k: u32| {
                Ok::<_, Infallible>(Cow::Borrowed(pool.get(k as usize).unwrap().as_slice()))
            };
            let plain: Vec<bool> = recipes
                .iter()
                .map(|r| {
                    let whole: Vec<u8> = r
                        .iter()
                        .flat_map(|&k| pool.get(k as usize).unwrap().iter().copied())
                        .collect();
                    find_ci(&whole, &needle).is_some()
                })
                .collect();
            let mut s = PieceSearcher::<u32>::new(&needle).with_limits(max_pieces, 16);
            if preload {
                for (k, bytes) in pool.iter().enumerate() {
                    s.observe(k as u32, bytes);
                }
            }
            let first: Vec<bool> = recipes
                .iter()
                .map(|r| s.recipe_matches(r, lookup).unwrap())
                .collect();
            // Again, backwards, with everything warm.
            let mut second: Vec<bool> = recipes
                .iter()
                .rev()
                .map(|r| s.recipe_matches(r, lookup).unwrap())
                .collect();
            second.reverse();
            prop_assert_eq!(&first, &plain);
            prop_assert_eq!(&second, &plain);
        }

        /// The long-needle path over shared pieces: pool pieces of 0–300
        /// bytes, a needle of 66–200 bytes drawn from one of the messages
        /// (case flipped, sometimes one byte changed), rows searched in
        /// two passes with warm memory, against the plain scan.
        #[test]
        fn long_needles_over_shared_pieces_in_two_passes(
            pool in proptest::collection::vec(
                proptest::collection::vec(
                    prop_oneof![
                        6 => prop_oneof![Just(b'a'), Just(b'B'), Just(b'c'), Just(b'\n')],
                        1 => proptest::num::u8::ANY,
                    ],
                    0..300),
                1..8),
            recipes in proptest::collection::vec(
                (proptest::collection::vec(any::<prop::sample::Index>(), 0..7), 0usize..5),
                1..9),
            pick in any::<prop::sample::Index>(),
            start in any::<prop::sample::Index>(),
            len in 66usize..=200,
            flips in proptest::collection::vec(any::<bool>(), 200),
            change in any::<Option<(prop::sample::Index, u8)>>(),
            preload in any::<bool>(),
            max_pieces in prop_oneof![Just(usize::MAX), 0usize..8],
            max_verified in prop_oneof![Just(usize::MAX), 0usize..20],
        ) {
            let recipes: Vec<(Vec<u32>, usize)> = recipes
                .iter()
                .map(|(r, head)| (r.iter().map(|i| i.index(pool.len()) as u32).collect(), *head))
                .collect();
            let whole = |r: &[u32]| -> Vec<u8> {
                r.iter().flat_map(|&k| pool.get(k as usize).unwrap().iter().copied()).collect()
            };
            // The needle: a slice of one message, padded when that is short.
            let from = whole(&recipes[pick.index(recipes.len())].0);
            let at = start.index(from.len().max(1)).min(from.len().saturating_sub(len));
            let mut needle = from.get(at..(at + len).min(from.len())).unwrap().to_vec();
            needle.resize(len, b'a');
            flip_case(&mut needle, &flips);
            if let Some((i, to)) = change {
                needle[i.index(len)] = to;
            }
            let lookup = |k: u32| {
                Ok::<_, Infallible>(Cow::Borrowed(pool.get(k as usize).unwrap().as_slice()))
            };
            let plain: Vec<bool> = recipes
                .iter()
                .map(|(r, _)| find_ci(&whole(r), &needle).is_some())
                .collect();
            // Single recipes, twice.
            let mut s = PieceSearcher::<u32>::new(&needle).with_limits(max_pieces, max_verified);
            if preload {
                for (k, bytes) in pool.iter().enumerate() {
                    s.observe(k as u32, bytes);
                }
            }
            for _ in 0..2 {
                let got: Vec<bool> = recipes
                    .iter()
                    .map(|(r, _)| s.recipe_matches(r, lookup).unwrap())
                    .collect();
                prop_assert_eq!(&got, &plain);
            }
            // Rows: recipe i is the request, recipe i + 1 the response.
            let searcher =
                PieceSearcher::<u32>::new(&needle).with_limits(max_pieces, max_verified);
            let mut rows = RowSearch::<u32, usize>::with_searcher(searcher);
            let row = |i: usize| {
                let (req, head) = &recipes[i];
                let resp = recipes.get(i + 1).map(|(r, head)| RecipeRef::new(r, *head));
                (RecipeRef::new(req, *head), resp)
            };
            let mut first = Vec::new();
            for i in 0..recipes.len() {
                let (req, resp) = row(i);
                first.push(rows.head_pass(i, req, resp, lookup).unwrap());
            }
            if let Some(wanted) = rows.take_wanted() {
                for k in wanted {
                    rows.searcher().observe(k, pool.get(k as usize).unwrap());
                }
            }
            for i in 0..recipes.len() {
                let (req, resp) = row(i);
                let want = plain[i] || plain.get(i + 1).copied().unwrap_or(false);
                let got = rows.body_pass(i, req, resp, lookup).unwrap();
                prop_assert_eq!(got, want, "row {}", i);
                prop_assert!(!first[i] || want, "pass 1 decided a row that does not match");
            }
        }
    }
}
