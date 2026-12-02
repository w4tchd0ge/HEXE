//! The one [`Operation`] behind every codec and hash operation: a thin
//! adapter that calls the Transmuter's [`Transform::apply`], so the codec
//! code exists once (docs/ux/cauldron.md §14.3).
//!
//! Encoders that grow their input are applied chunk by chunk on boundaries
//! where the transform is a homomorphism (any byte for URL/hex, multiples of
//! three bytes for base64, five for base32, UTF-8 sequence starts for HTML),
//! stopping as soon as the output would pass the limit: the output never
//! grows far past it, and the bytes are identical to one `Transform::apply`
//! over the whole input (property-tested in `ops::tests`).

use crate::transmuter::{DecodeError, Transform};

use super::{check_len, Capped, Cost, OpError, Operation};

/// The smallest gzip member: a 10-byte header, an empty fixed-Huffman block
/// (2 bytes) and the 8-byte trailer.
const MIN_GZIP_MEMBER: usize = 20;

/// Work units charged per possible gzip member: starting a member resets
/// the inflater, measured at ~2.8 µs a member in release
/// (`compression::tests::gzip_member_timings`), i.e. ~55 units of ~50 ns.
const GZIP_MEMBER_UNITS: u64 = 64;

/// What a decompressor holds besides its output: the 32 KiB window and the
/// decoder state.
const INFLATE_STATE: u64 = 64 * 1024;

/// Default chunk size for growing encoders (65 535 = 3 × 5 × 4369: a multiple
/// of 3 for base64 and of 5 for base32).
const CHUNK: usize = 3 * 5 * 4369;

/// Where a growing encoder may be split.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Split {
    /// The output is never larger than the input plus a constant (decoders,
    /// digests): apply once, then check the size.
    No,
    /// Anywhere (byte-wise encoders).
    Byte,
    /// At multiples of three input bytes (base64).
    Triplet,
    /// At multiples of five input bytes (base32: 5 bytes ↔ 8 characters).
    Quintet,
    /// Before any byte that is not a UTF-8 continuation byte (text-wise
    /// encoders; invalid sequences never span such a byte).
    Utf8,
}

/// A Transmuter transform as a Cauldron operation.
#[derive(Debug, Clone, Copy)]
pub(super) struct TransformOp {
    id: &'static str,
    transform: Transform,
    split: Split,
    chunk: usize,
}

impl TransformOp {
    /// Wraps `transform` under the Cauldron id `id`.
    pub(super) fn new(id: &'static str, transform: Transform, split: Split) -> Self {
        Self {
            id,
            transform,
            split,
            chunk: CHUNK,
        }
    }

    /// Same with a custom chunk size (tests exercise the chunked path with
    /// tiny chunks). A triplet (quintet) split rounds `chunk` up to a
    /// multiple of 3 (5).
    #[cfg(test)]
    pub(super) fn with_chunk(mut self, chunk: usize) -> Self {
        self.chunk = match self.split {
            Split::Triplet => chunk.max(1).div_ceil(3) * 3,
            Split::Quintet => chunk.max(1).div_ceil(5) * 5,
            _ => chunk.max(1),
        };
        self
    }

    /// End of the chunk starting at `start`.
    fn chunk_end(&self, input: &[u8], start: usize) -> usize {
        let mut end = start.saturating_add(self.chunk).min(input.len());
        if self.split == Split::Utf8 {
            while input.get(end).is_some_and(|b| b & 0xC0 == 0x80) {
                end += 1;
            }
        }
        end
    }
}

impl Operation for TransformOp {
    fn id(&self) -> &'static str {
        self.id
    }

    fn transform(&self) -> Option<Transform> {
        Some(self.transform)
    }

    fn cost(&self, input_len: usize) -> Cost {
        let mut cost = Cost::linear(input_len);
        if matches!(
            self.transform,
            Transform::GzipDecode | Transform::DeflateDecode
        ) {
            // The inflate window and state; the output is bounded by the cap.
            cost.memory = INFLATE_STATE;
        }
        if self.transform == Transform::GzipDecode {
            // Every member restarts the inflater (TX-T2R): charged for as
            // many members as the input can hold.
            let members = u64::try_from(input_len / MIN_GZIP_MEMBER).unwrap_or(u64::MAX);
            cost.work = cost
                .work
                .saturating_add(members.saturating_mul(GZIP_MEMBER_UNITS));
        }
        cost
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        // A decompressor stops inflating at the step's cap, not at the global
        // one: a small cap also bounds what it holds.
        let cap = u64::try_from(limit).unwrap_or(u64::MAX);
        if let Some(out) = self.transform.decompress_within(input, cap) {
            return check_len(out.map_err(decode_error)?, limit);
        }
        if self.split == Split::No || input.len() <= self.chunk {
            return check_len(apply(&self.transform, input)?, limit);
        }
        let mut out = Capped::new(limit, input.len());
        let mut start = 0;
        while start < input.len() {
            let end = self.chunk_end(input, start);
            let piece = input.get(start..end).unwrap_or_default();
            out.push(&apply(&self.transform, piece)?)?;
            start = end;
        }
        Ok(out.into_inner())
    }
}

/// `Transform::apply`, with the decompressors' own size cap reported as
/// [`OpError::OutputTooLarge`] (`output exceeds 64 MiB`) like every other.
fn apply(transform: &Transform, input: &[u8]) -> Result<Vec<u8>, OpError> {
    transform.apply(input).map_err(decode_error)
}

/// A decoder's error, with a size cap reported like every other.
fn decode_error(e: DecodeError) -> OpError {
    match e {
        DecodeError::OutputTooLarge { limit } => OpError::OutputTooLarge {
            limit: usize::try_from(limit).unwrap_or(usize::MAX),
        },
        other => OpError::Decode(other),
    }
}
