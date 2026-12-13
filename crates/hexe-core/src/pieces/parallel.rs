//! Decoding and scanning stored pieces on worker threads.
//!
//! The per-piece work of a search (unpack, then [`Needle::scan`]) is a
//! pure function, so [`observe_stored`] runs it on scoped threads and
//! merges the results into the [`PieceSearcher`] on the calling thread.
//!
//! Memory is bounded: pieces are taken from the caller's iterator in
//! batches of about [`ScanOptions::batch_bytes`] stored bytes, and each
//! worker holds one decoded piece at a time. A piece that does not decode
//! is an error for the caller, never a panic and never a silent miss.

use std::hash::Hash;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use super::codec::{unpack, unpack_exact, Codec, CodecError};
use super::search::{Needle, PieceScan, PieceSearcher};

/// Most worker threads used by default.
pub const MAX_WORKERS: usize = 8;

/// A batch smaller than this is scanned on the calling thread: starting
/// threads would cost more than the work.
const SERIAL_BELOW: usize = 64 * 1024;

/// The machine's parallelism, capped at [`MAX_WORKERS`]; at least 1.
pub fn default_workers() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get().min(MAX_WORKERS))
}

/// How [`observe_stored`] works.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScanOptions {
    /// Worker threads; `0` and `1` scan on the calling thread.
    pub workers: usize,
    /// Stored bytes gathered before a batch is scanned.
    pub batch_bytes: usize,
    /// Largest decoded piece accepted.
    pub piece_cap: usize,
}

impl Default for ScanOptions {
    /// [`default_workers`], 8 MiB batches, pieces up to 1 MiB decoded
    /// (the chunker's largest piece).
    fn default() -> Self {
        Self {
            workers: default_workers(),
            batch_bytes: 8 * 1024 * 1024,
            piece_cap: super::chunk::MAX_PIECE,
        }
    }
}

/// Why [`observe_stored`] stopped.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ScanError<E> {
    /// The caller's iterator failed.
    #[error("reading a stored piece failed")]
    Source(E),
    /// A stored piece does not decode.
    #[error(transparent)]
    Codec(CodecError),
    /// A worker thread died.
    #[error("a scan worker failed")]
    Worker,
}

/// What [`observe_stored`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ScanReport {
    /// Pieces decoded and scanned (known keys are skipped).
    pub pieces: u64,
    /// Their stored bytes.
    pub stored_bytes: u64,
    /// Time spent decoding compressed pieces, summed over the workers
    /// (processor time, not wall time, when there are several).
    pub decode: Duration,
}

/// One worker's results: (position in the batch, scan), time decoding.
type Scanned = (Vec<(usize, PieceScan)>, Duration);

/// A stored piece in a batch: its key, codec, stored bytes and, when the
/// store recorded one, the exact length it must decode to.
type Item<K, B> = (K, Codec, B, Option<usize>);

/// Decodes one stored piece: to exactly `exact` bytes when given (at most
/// `cap`), else to at most `cap`.
fn decode_one(
    stored: &[u8],
    codec: Codec,
    exact: Option<usize>,
    cap: usize,
) -> Result<std::borrow::Cow<'_, [u8]>, CodecError> {
    match exact {
        Some(len) if len > cap => Err(CodecError::TooLarge(cap)),
        Some(len) => unpack_exact(stored, codec, len),
        None => unpack(stored, codec, cap),
    }
}

/// Decodes and scans the pieces of `batch` that `next` hands out.
fn work<K, B: AsRef<[u8]>>(
    needle: &Needle,
    batch: &[Item<K, B>],
    next: &AtomicUsize,
    failed: &AtomicBool,
    cap: usize,
) -> Result<Scanned, CodecError> {
    let mut out = Vec::new();
    let mut decode = Duration::ZERO;
    while !failed.load(Ordering::Relaxed) {
        let at = next.fetch_add(1, Ordering::Relaxed);
        let Some((_, codec, stored, exact)) = batch.get(at) else {
            break;
        };
        let scan = if *codec == Codec::Raw {
            decode_one(stored.as_ref(), *codec, *exact, cap).map(|raw| needle.scan(&raw))
        } else {
            let start = Instant::now();
            let raw = decode_one(stored.as_ref(), *codec, *exact, cap);
            decode += start.elapsed();
            raw.map(|raw| needle.scan(&raw))
        };
        match scan {
            Ok(scan) => out.push((at, scan)),
            Err(e) => {
                failed.store(true, Ordering::Relaxed);
                return Err(e);
            }
        }
    }
    Ok((out, decode))
}

/// Scans one batch and merges it into the searcher.
fn flush<K, B, E>(
    searcher: &mut PieceSearcher<K>,
    batch: &mut Vec<Item<K, B>>,
    bytes: usize,
    opts: &ScanOptions,
    report: &mut ScanReport,
) -> Result<(), ScanError<E>>
where
    K: Copy + Eq + Hash + Sync,
    B: AsRef<[u8]> + Sync,
{
    if batch.is_empty() {
        return Ok(());
    }
    let needle = searcher.needle().clone();
    let (next, failed) = (AtomicUsize::new(0), AtomicBool::new(false));
    let workers = if bytes < SERIAL_BELOW {
        1
    } else {
        opts.workers.clamp(1, batch.len())
    };
    let cap = opts.piece_cap;
    let mut results: Vec<Result<Scanned, ScanError<E>>> = Vec::with_capacity(workers);
    if workers == 1 {
        results.push(work(&needle, batch, &next, &failed, cap).map_err(ScanError::Codec));
    } else {
        let (needle, items) = (&*needle, batch.as_slice());
        let (next, failed) = (&next, &failed);
        std::thread::scope(|scope| {
            let handles: Vec<_> = (0..workers)
                .map(|_| scope.spawn(move || work(needle, items, next, failed, cap)))
                .collect();
            for handle in handles {
                results.push(match handle.join() {
                    Ok(done) => done.map_err(ScanError::Codec),
                    Err(_) => Err(ScanError::Worker),
                });
            }
        });
    }
    for result in results {
        let (scans, decode) = result?;
        report.decode += decode;
        for (at, scan) in scans {
            if let Some((key, ..)) = batch.get(at) {
                searcher.observe_scanned(*key, scan);
            }
        }
    }
    report.pieces += batch.len() as u64;
    report.stored_bytes += bytes as u64;
    batch.clear();
    Ok(())
}

/// Decodes and scans stored pieces, `(key, codec, stored bytes)`, and
/// feeds the results to `searcher`. Pieces the searcher already knows are
/// skipped without decoding. Stops at the first error: one from the
/// iterator, or a piece that does not decode to at most
/// [`ScanOptions::piece_cap`] bytes.
pub fn observe_stored<K, B, E>(
    searcher: &mut PieceSearcher<K>,
    pieces: impl IntoIterator<Item = Result<(K, Codec, B), E>>,
    opts: &ScanOptions,
) -> Result<ScanReport, ScanError<E>>
where
    K: Copy + Eq + Hash + Sync,
    B: AsRef<[u8]> + Sync,
{
    let pieces = pieces
        .into_iter()
        .map(|p| p.map(|(key, codec, stored)| (key, codec, stored, None)));
    observe_items(searcher, pieces, opts)
}

/// [`observe_stored`] for pieces with the length the store recorded,
/// `(key, codec, stored bytes, length)`: a piece that does not decode to
/// exactly its length is an error, as it is for a read of it.
pub fn observe_stored_exact<K, B, E>(
    searcher: &mut PieceSearcher<K>,
    pieces: impl IntoIterator<Item = Result<(K, Codec, B, usize), E>>,
    opts: &ScanOptions,
) -> Result<ScanReport, ScanError<E>>
where
    K: Copy + Eq + Hash + Sync,
    B: AsRef<[u8]> + Sync,
{
    let pieces = pieces
        .into_iter()
        .map(|p| p.map(|(key, codec, stored, len)| (key, codec, stored, Some(len))));
    observe_items(searcher, pieces, opts)
}

/// [`observe_stored`] and [`observe_stored_exact`].
fn observe_items<K, B, E>(
    searcher: &mut PieceSearcher<K>,
    pieces: impl IntoIterator<Item = Result<Item<K, B>, E>>,
    opts: &ScanOptions,
) -> Result<ScanReport, ScanError<E>>
where
    K: Copy + Eq + Hash + Sync,
    B: AsRef<[u8]> + Sync,
{
    let mut report = ScanReport::default();
    let mut batch: Vec<Item<K, B>> = Vec::new();
    let mut bytes = 0usize;
    for piece in pieces {
        let (key, codec, stored, exact) = piece.map_err(ScanError::Source)?;
        if searcher.knows(&key) {
            continue;
        }
        bytes = bytes.saturating_add(stored.as_ref().len());
        batch.push((key, codec, stored, exact));
        if bytes >= opts.batch_bytes.max(1) {
            flush(searcher, &mut batch, bytes, opts, &mut report)?;
            bytes = 0;
        }
    }
    flush(searcher, &mut batch, bytes, opts, &mut report)?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::borrow::Cow;
    use std::convert::Infallible;

    use super::super::codec::{pack, PackHint, PackParams};
    use super::*;

    /// 400 pieces of varied text, packed as the store would.
    fn stored() -> Vec<(u32, Codec, Vec<u8>, Vec<u8>)> {
        (0..400u32)
            .map(|k| {
                let raw: Vec<u8> = format!(
                    "piece {k} starts; {} ; marker-{} ends",
                    "lorem ipsum dolor ".repeat(1 + (k as usize % 40)),
                    k % 7
                )
                .into_bytes();
                let (packed, codec) = pack(&raw, PackHint::Unknown, &PackParams::default());
                (k, codec, packed.into_owned(), raw)
            })
            .collect()
    }

    fn options(workers: usize, batch_bytes: usize) -> ScanOptions {
        ScanOptions {
            workers,
            batch_bytes,
            piece_cap: 1 << 20,
        }
    }

    #[test]
    fn workers_and_batches_change_nothing() {
        let pieces = stored();
        assert!(pieces.iter().any(|p| p.1 == Codec::Zstd));
        assert!(pieces.iter().any(|p| p.1 == Codec::Raw));
        let never = |_| -> Result<Cow<'static, [u8]>, &'static str> { Err("looked up") };
        for needle in [&b"MARKER-3 ends"[..], b"ends", b"dolor ; marker", b"absent"] {
            let mut plain = PieceSearcher::<u32>::new(needle);
            for (k, _, _, raw) in &pieces {
                plain.observe(*k, raw);
            }
            // Small batches force threads onto tiny batches too.
            for (workers, batch) in [(1, 1 << 20), (4, 1 << 20), (8, 100_000), (3, 1)] {
                let mut s = PieceSearcher::<u32>::new(needle);
                let items = pieces
                    .iter()
                    .map(|(k, c, z, _)| Ok::<_, Infallible>((*k, *c, z.as_slice())));
                let report = observe_stored(&mut s, items, &options(workers, batch)).unwrap();
                assert_eq!(report.pieces, 400);
                let (got, want) = (s.stats(), plain.stats());
                assert_eq!(got.pieces_scanned, want.pieces_scanned);
                assert_eq!(got.bytes_scanned, want.bytes_scanned, "{workers} workers");
                for a in 0..399u32 {
                    let recipe = [a, a + 1, (a * 7) % 400];
                    assert_eq!(
                        s.recipe_matches(&recipe, never),
                        plain.recipe_matches(&recipe, never),
                    );
                }
                // Fed again: everything is known, nothing is decoded.
                let again = pieces
                    .iter()
                    .map(|(k, c, z, _)| Ok::<_, Infallible>((*k, *c, z.as_slice())));
                let report = observe_stored(&mut s, again, &options(workers, batch)).unwrap();
                assert_eq!(report, ScanReport::default());
            }
        }
    }

    #[test]
    fn a_piece_that_does_not_decode_is_an_error() {
        let mut pieces = stored();
        let bad = pieces.iter().position(|p| p.1 == Codec::Zstd).unwrap();
        pieces[bad].2 = b"not a zstd frame".to_vec();
        for workers in [1, 4] {
            let mut s = PieceSearcher::<u32>::new(b"ends");
            let items = pieces
                .iter()
                .map(|(k, c, z, _)| Ok::<_, Infallible>((*k, *c, z.as_slice())));
            let e = observe_stored(&mut s, items, &options(workers, 1 << 20)).unwrap_err();
            assert_eq!(e, ScanError::Codec(CodecError::BadFrame));
        }
        // Larger than the cap: an error too, not a truncated piece.
        let pieces = stored();
        let mut s = PieceSearcher::<u32>::new(b"ends");
        let items = pieces
            .iter()
            .map(|(k, c, z, _)| Ok::<_, Infallible>((*k, *c, z.as_slice())));
        let e = observe_stored(&mut s, items, &options(4, 1 << 20).with_cap(64)).unwrap_err();
        assert_eq!(e, ScanError::Codec(CodecError::TooLarge(64)));
    }

    /// With recorded lengths: the right length scans as without them, one
    /// byte off either way is an error, raw or packed.
    #[test]
    fn exact_lengths_are_checked() {
        let pieces = stored();
        for workers in [1, 4] {
            let mut s = PieceSearcher::<u32>::new(b"ends");
            let items = pieces
                .iter()
                .map(|(k, c, z, raw)| Ok::<_, Infallible>((*k, *c, z.as_slice(), raw.len())));
            let report = observe_stored_exact(&mut s, items, &options(workers, 1 << 20)).unwrap();
            assert_eq!(report.pieces, pieces.len() as u64);
        }
        for codec in [Codec::Raw, Codec::Zstd] {
            let at = pieces.iter().position(|p| p.1 == codec).unwrap();
            for off in [-1i64, 1] {
                let mut s = PieceSearcher::<u32>::new(b"ends");
                let items = pieces.iter().enumerate().map(|(i, (k, c, z, raw))| {
                    let len = if i == at {
                        (raw.len() as i64 + off) as usize
                    } else {
                        raw.len()
                    };
                    Ok::<_, Infallible>((*k, *c, z.as_slice(), len))
                });
                let e = observe_stored_exact(&mut s, items, &options(4, 1 << 20)).unwrap_err();
                assert!(
                    matches!(e, ScanError::Codec(CodecError::WrongLength(_))),
                    "{codec:?} {off}: {e:?}"
                );
            }
        }
    }

    #[test]
    fn the_source_error_passes_through() {
        let mut s = PieceSearcher::<u32>::new(b"x");
        let items = [
            Ok((1u32, Codec::Raw, &b"abc"[..])),
            Err("row gone"),
            Ok((2, Codec::Raw, &b"x"[..])),
        ];
        let e = observe_stored(&mut s, items, &ScanOptions::default()).unwrap_err();
        assert_eq!(e, ScanError::Source("row gone"));
        assert!(default_workers() >= 1 && default_workers() <= MAX_WORKERS);
    }

    impl ScanOptions {
        fn with_cap(mut self, cap: usize) -> Self {
            self.piece_cap = cap;
            self
        }
    }
}
