//! Content-defined chunking with a gear hash (FastCDC style).
//!
//! A rolling hash `h = (h << 1) + GEAR[byte]` runs over the bytes; a piece
//! ends after the byte where the top `log2(avg)` bits of `h` are all zero.
//! Each byte's contribution is shifted out after 64 steps and the hash
//! starts afresh in every piece (at most 64 bytes before `min`), so a cut
//! depends on at most the last 64 bytes, and never on bytes before the
//! start of its piece: with `min < 64` the first decisions of a piece see
//! fewer than 64 bytes. An insertion early in a body moves the cuts after
//! it with the content, and unchanged content cuts the same way again once
//! a cut falls inside it.
//!
//! No piece is shorter than `min` (except the last one of the input) or
//! longer than `max`. The search for a cut starts at `min`, so the mean
//! piece is about `min + avg` bytes, capped by `max`.
//!
//! **On-disk constant.** [`GEAR`] decides where every stored body is cut;
//! changing it (or the hash) makes new pieces stop deduplicating against
//! stored ones. The table is generated at compile time by splitmix64 from
//! [`GEAR_SEED`] and pinned by a test.

use std::ops::Range;

/// Seed of the gear table (`"hexe_pc1"` as big-endian bytes).
pub const GEAR_SEED: u64 = 0x6865_7865_5f70_6331;

/// The gear table: 256 pseudo-random words, one per byte value.
pub const GEAR: [u64; 256] = gear_table(GEAR_SEED);

/// Smallest average piece size accepted.
pub const MIN_AVG: usize = 64;
/// Largest average piece size accepted.
pub const MAX_AVG: usize = 64 * 1024;
/// Largest maximum piece size accepted.
pub const MAX_PIECE: usize = 1024 * 1024;

/// How many bytes back a cut decision looks (the hash is 64 bits wide and
/// shifts by one per byte).
const WINDOW: usize = 64;

/// One splitmix64 step: the new state and the output word.
const fn splitmix64(state: u64) -> (u64, u64) {
    let state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    (state, z ^ (z >> 31))
}

/// The first 256 splitmix64 outputs from `seed`.
const fn gear_table(seed: u64) -> [u64; 256] {
    let mut table = [0u64; 256];
    let mut state = seed;
    let mut i = 0;
    while i < 256 {
        let (next, word) = splitmix64(state);
        state = next;
        table[i] = word;
        i += 1;
    }
    table
}

/// Why a set of chunk sizes was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ChunkParamError {
    /// The average is not a power of two between 64 B and 64 KiB.
    #[error("average piece size {0} is not a power of two between 64 B and 64 KiB")]
    BadAverage(usize),
    /// The sizes are not ordered `1 <= min <= avg <= max <= 1 MiB`.
    #[error("piece sizes must satisfy 1 <= min <= avg <= max <= 1 MiB (got {min}/{avg}/{max})")]
    BadBounds {
        /// The minimum given.
        min: usize,
        /// The average given.
        avg: usize,
        /// The maximum given.
        max: usize,
    },
}

/// Piece sizes of the chunker. Only valid combinations can be built.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ChunkParams {
    min: usize,
    avg: usize,
    max: usize,
    mask: u64,
}

impl ChunkParams {
    /// Sizes for an average of `avg` bytes (a power of two between 64 B and
    /// 64 KiB): `min = avg / 4`, `max = avg * 4`.
    pub fn with_avg(avg: usize) -> Result<Self, ChunkParamError> {
        Self::new(avg / 4, avg, avg.saturating_mul(4))
    }

    /// Explicit sizes: `avg` a power of two between 64 B and 64 KiB and
    /// `1 <= min <= avg <= max <= 1 MiB`.
    pub fn new(min: usize, avg: usize, max: usize) -> Result<Self, ChunkParamError> {
        if !avg.is_power_of_two() || !(MIN_AVG..=MAX_AVG).contains(&avg) {
            return Err(ChunkParamError::BadAverage(avg));
        }
        if min == 0 || min > avg || max < avg || max > MAX_PIECE {
            return Err(ChunkParamError::BadBounds { min, avg, max });
        }
        // `avg` is a power of two in 2^6..=2^16, so `bits` is 6..=16 and
        // the shift below stays inside the word.
        let bits = avg.trailing_zeros();
        Ok(Self {
            min,
            avg,
            max,
            mask: u64::MAX << (64 - bits),
        })
    }

    /// The shortest piece (except the last one of an input).
    pub const fn min(&self) -> usize {
        self.min
    }

    /// The average the cut mask is sized for.
    pub const fn avg(&self) -> usize {
        self.avg
    }

    /// The longest piece.
    pub const fn max(&self) -> usize {
        self.max
    }
}

/// Length of the first piece of `data`: `0` only for empty input.
pub fn cut_len(data: &[u8], params: &ChunkParams) -> usize {
    let len = data.len();
    if len <= params.min {
        return len;
    }
    let end = len.min(params.max);
    // Warm the hash on the bytes before `min` so the first cut decision
    // already sees a full window, as every later one does.
    let warm = params.min.saturating_sub(WINDOW);
    let mut h = 0u64;
    // One reference to the table for the whole loop. `GEAR` is a `const`:
    // naming it inside the loop makes an unoptimised (dev/test) build copy
    // all 2 KiB of it for every byte, and a 64 MiB body then takes seconds
    // to cut (the scanner's huge-body tests ran past their time limit).
    let gear: &[u64; 256] = &GEAR;
    for &b in data.get(warm..params.min).unwrap_or_default() {
        h = (h << 1).wrapping_add(gear[usize::from(b)]);
    }
    for (i, &b) in data
        .get(params.min..end)
        .unwrap_or_default()
        .iter()
        .enumerate()
    {
        h = (h << 1).wrapping_add(gear[usize::from(b)]);
        if h & params.mask == 0 {
            return params.min + i + 1;
        }
    }
    end
}

/// The pieces of `data` as byte ranges, in order. See [`chunks`].
#[derive(Debug, Clone)]
pub struct Chunks<'a> {
    data: &'a [u8],
    params: ChunkParams,
    pos: usize,
}

impl Iterator for Chunks<'_> {
    type Item = Range<usize>;

    fn next(&mut self) -> Option<Range<usize>> {
        let rest = self.data.get(self.pos..)?;
        let n = cut_len(rest, &self.params);
        if n == 0 {
            return None;
        }
        let start = self.pos;
        self.pos = start + n;
        Some(start..self.pos)
    }
}

/// Cuts `data` into pieces: consecutive, non-empty ranges that cover it
/// exactly. Deterministic (same bytes and sizes, same cuts); empty input
/// yields nothing; nothing is allocated.
pub fn chunks<'a>(data: &'a [u8], params: &ChunkParams) -> Chunks<'a> {
    Chunks {
        data,
        params: *params,
        pos: 0,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    /// Fixed pseudo-random text (letters, digits, spaces, line ends): the
    /// input of the pinned-cut tests. Never change it.
    pub(crate) fn pinned_input(len: usize) -> Vec<u8> {
        const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789 \n<>/=\"";
        let mut state = 0x6865_7865u32;
        (0..len)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                ALPHABET[(state >> 24) as usize % ALPHABET.len()]
            })
            .collect()
    }

    /// Where pieces end is an on-disk format: pieces cut differently stop
    /// deduplicating against stored ones. A change here needs a new format
    /// version, not a new expected list.
    #[test]
    fn cuts_are_pinned() {
        let data = pinned_input(6000);
        let ends =
            |params: &ChunkParams| -> Vec<usize> { chunks(&data, params).map(|r| r.end).collect() };
        assert_eq!(ends(&ChunkParams::with_avg(1024).unwrap()), PINNED_1024);
        assert_eq!(ends(&ChunkParams::with_avg(256).unwrap()), PINNED_256);
    }

    const PINNED_256: [usize; 23] = [
        147, 612, 795, 1179, 1383, 1613, 1689, 2013, 2321, 2403, 3149, 3300, 3533, 3607, 4117,
        4577, 4677, 4899, 5184, 5416, 5503, 5610, 6000,
    ];
    const PINNED_1024: [usize; 5] = [1179, 1689, 3149, 5184, 6000];

    /// A valid set of sizes for any three numbers.
    pub(crate) fn params_from(avg_pow: u32, min_frac: usize, max_mul: usize) -> ChunkParams {
        let avg = 1usize << (6 + avg_pow % 11);
        let min = (avg * (1 + min_frac % 16) / 16).max(1);
        let max = (avg * (1 + max_mul % 8)).min(MAX_PIECE);
        ChunkParams::new(min, avg, max).unwrap()
    }

    fn noise(len: usize, seed: u64) -> Vec<u8> {
        let mut state = seed;
        (0..len)
            .map(|_| {
                let (next, word) = splitmix64(state);
                state = next;
                (word >> 32) as u8
            })
            .collect()
    }

    #[test]
    fn the_gear_table_is_pinned() {
        // An on-disk-format constant: these values must never change.
        assert_eq!(GEAR[0], 0xbdd3_7cf6_6d6f_3a27);
        assert_eq!(GEAR[1], 0x12b9_3e7d_4eb6_9355);
        assert_eq!(GEAR[2], 0xfa65_90cb_5fec_1fd0);
        assert_eq!(GEAR[127], 0x3849_4dc5_8a14_bbae);
        assert_eq!(GEAR[255], 0x0918_c738_11b0_ff1e);
        assert_eq!(GEAR.iter().fold(0, |a, b| a ^ b), 0x017e_01ce_e38e_7f59);
    }

    #[test]
    fn params_are_validated() {
        let p = ChunkParams::with_avg(1024).unwrap();
        assert_eq!((p.min(), p.avg(), p.max()), (256, 1024, 4096));
        assert!(ChunkParams::with_avg(64).is_ok());
        assert!(ChunkParams::with_avg(64 * 1024).is_ok());
        for bad in [0, 1, 32, 100, 1000, 128 * 1024, usize::MAX] {
            assert_eq!(
                ChunkParams::with_avg(bad),
                Err(ChunkParamError::BadAverage(bad))
            );
        }
        assert!(ChunkParams::new(0, 64, 64).is_err());
        assert!(ChunkParams::new(65, 64, 64).is_err());
        assert!(ChunkParams::new(1, 64, 63).is_err());
        assert!(ChunkParams::new(1, 64, MAX_PIECE + 1).is_err());
        assert!(ChunkParams::new(1, 64, 64).is_ok());
    }

    #[test]
    fn edge_inputs() {
        let p = ChunkParams::with_avg(64).unwrap();
        assert_eq!(chunks(b"", &p).count(), 0);
        assert_eq!(chunks(b"x", &p).collect::<Vec<_>>(), vec![0..1]);
        // All-same bytes: the hash settles, so every piece has one length
        // (min or max); either way the input is covered.
        let same = vec![0x41u8; 10_000];
        let cuts: Vec<_> = chunks(&same, &p).collect();
        assert_eq!(cuts.first().map(|r| r.start), Some(0));
        assert_eq!(cuts.last().map(|r| r.end), Some(same.len()));
        assert!(cuts.windows(2).all(|w| w[0].end == w[1].start));
        assert!(cuts.iter().all(|r| r.len() <= p.max()));
    }

    #[test]
    fn sizes_are_respected_and_the_mean_is_near_the_average() {
        let data = noise(1 << 20, 7);
        for avg in [64usize, 256, 1024, 4096, 65536] {
            let p = ChunkParams::with_avg(avg).unwrap();
            let cuts: Vec<_> = chunks(&data, &p).collect();
            let (last, body) = cuts.split_last().unwrap();
            assert!(last.len() <= p.max());
            assert!(body
                .iter()
                .all(|r| r.len() >= p.min() && r.len() <= p.max()));
            let mean = data.len() / cuts.len();
            assert!(
                mean > avg / 2 && mean < avg * 2,
                "avg {avg}: mean piece {mean}"
            );
        }
    }

    #[test]
    fn cuts_resynchronise_after_an_insertion() {
        let p = ChunkParams::with_avg(256).unwrap();
        let base = noise(64 * 1024, 11);
        let mut edited = base.clone();
        edited.splice(1000..1000, b"inserted token 0123456789".iter().copied());
        let pieces = |d: &[u8]| -> std::collections::HashSet<Vec<u8>> {
            chunks(d, &p).map(|r| d.get(r).unwrap().to_vec()).collect()
        };
        let (a, b) = (pieces(&base), pieces(&edited));
        let shared = a.intersection(&b).count();
        assert!(
            shared * 10 >= a.len() * 9,
            "only {shared} of {} pieces survived a small insertion",
            a.len()
        );
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(64))]

        #[test]
        fn pieces_concatenate_to_the_input(
            data in proptest::collection::vec(proptest::num::u8::ANY, 0..6000),
            avg_pow in 0u32..11,
            min_frac in 0usize..16,
            max_mul in 0usize..8,
        ) {
            let p = params_from(avg_pow, min_frac, max_mul);
            let mut joined = Vec::new();
            let mut at = 0;
            for r in chunks(&data, &p) {
                proptest::prop_assert_eq!(r.start, at);
                proptest::prop_assert!(!r.is_empty() && r.len() <= p.max());
                at = r.end;
                joined.extend_from_slice(data.get(r).unwrap());
            }
            proptest::prop_assert_eq!(&joined, &data);
            // Deterministic.
            let again: Vec<_> = chunks(&data, &p).collect();
            let first: Vec<_> = chunks(&data, &p).collect();
            proptest::prop_assert_eq!(again, first);
        }
    }
}
