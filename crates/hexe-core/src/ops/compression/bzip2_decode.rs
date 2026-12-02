//! `bzip2-decode`: decompresses a bzip2 stream with `bzip2-rs` (decode
//! only; there is no `bzip2-encode`, for want of an acceptable pure-Rust
//! encoder, see transmutations-engine.md §7).
//!
//! `bzip2-rs` is unmaintained and can panic (`unreachable!`, `assert_eq!`,
//! slice indexing) on hostile input, so every call runs inside
//! [`crate::contain::contained`]: a panic is this step's error. Output is
//! read through its `DecoderReader` into the step's cap, 64 KiB at a time.
//!
//! **Stream CRC.** `bzip2-rs` checks each block's CRC against the block's
//! decoded data but never the stream CRC in the end-of-stream marker (its
//! own TODO), so a stream whose trailer is damaged would decode as if whole.
//! After a successful decode, [`stream_crc_matches`] walks the bitstream
//! for the 48-bit block and end-of-stream magics (they are not byte-aligned
//! and the format has no index), combines the stored block CRCs as bzip2
//! does (`combined = combined.rotate_left(1) ^ block_crc`) and compares the
//! result with the stored stream CRC. A magic number planted inside
//! compressed data can only make that comparison fail (a refusal), never
//! pass a stream the decoder rejected.

use bzip2_rs::DecoderReader;
use serde_json::Value;

use super::stream::{decoder_cost, drain, failed, guarded};
use crate::ops::{parse_args, ArgsError, Cost, NoArgs, OpCx, OpError, OpGroup, OpSpec, Operation};

/// What the decoder holds: the inverse-BWT vector (one `u32` per byte of a
/// block of up to 900 kB), the compressed block buffer (up to 900 kB) and
/// small tables.
const BZIP2_STATE: u64 = 6 * 1024 * 1024;

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "bzip2-decode",
    title: "Bzip2 decompress",
    group: OpGroup::Compression,
    help: "Decompress a bzip2 stream",
    description: "Decompresses a bzip2 stream (the `BZh` format), up to the output cap; \
                  every block CRC and the stream CRC are checked (the stream CRC by hexe, \
                  the decoder skips it). Only the first stream is \
                  decoded: bytes after its end are ignored. Empty or corrupt input is an \
                  error. CyberChef's low-memory option has no counterpart (the decoder's \
                  memory is fixed). There is no bzip2 compressor.",
    names: &["Bzip2 Decompress"],
    keywords: &["bzip2", "bz2", "compression", "decompress"],
    args: &[],
    build,
    summary: None,
};

/// A built `bzip2-decode`.
#[derive(Debug)]
struct Bzip2Decode;

fn build(raw: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let NoArgs {} = parse_args(&[], raw)?;
    Ok(Box::new(Bzip2Decode))
}

impl Operation for Bzip2Decode {
    fn id(&self) -> &str {
        SPEC.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        if input.is_empty() {
            return Err(failed("bzip2", &"empty input"));
        }
        let out = guarded("bzip2", || drain(DecoderReader::new(input), "bzip2", cx))?;
        match stream_crc_matches(input, cx)? {
            true => Ok(out),
            false => Err(failed("bzip2", &"the stream CRC does not match its blocks")),
        }
    }

    fn cost(&self, input_len: usize) -> Cost {
        decoder_cost(input_len, BZIP2_STATE)
    }
}

/// The magic number that opens a block.
const BLOCK_MAGIC: u64 = 0x3141_5926_5359;
/// The magic number of the end-of-stream marker.
const END_MAGIC: u64 = 0x1772_4538_5090;
/// The 48 bits a magic number occupies.
const MAGIC_MASK: u64 = (1 << 48) - 1;

/// The 32 bits of `input` from bit `at` (most significant bit first), if
/// the input holds them.
fn bits32(input: &[u8], at: usize) -> Option<u32> {
    let mut v = 0u32;
    for i in at..at.checked_add(32)? {
        let byte = *input.get(i / 8)?;
        v = (v << 1) | u32::from((byte >> (7 - i % 8)) & 1);
    }
    Some(v)
}

/// Whether the first stream's stored CRC equals the combination of its
/// stored block CRCs (module doc). Called only after the decoder accepted
/// the stream, so its end-of-stream marker exists; not finding one is a
/// mismatch. Cancellable: it checks `cx` every 64 KiB of input.
fn stream_crc_matches(input: &[u8], cx: &OpCx<'_>) -> Result<bool, OpError> {
    // The stream header `BZh<level>` is 32 bits; the first magic follows.
    let total = input.len().saturating_mul(8);
    let mut combined = 0u32;
    let mut window = 0u64;
    let mut filled = 0usize;
    let mut bit = 32usize;
    let mut next_check = 0usize;
    while bit < total {
        if bit >= next_check {
            cx.check()?;
            next_check = bit.saturating_add(64 * 1024 * 8);
        }
        let byte = input.get(bit / 8).copied().unwrap_or(0);
        window = (window << 1) | u64::from((byte >> (7 - bit % 8)) & 1);
        filled += 1;
        bit += 1;
        if filled < 48 {
            continue;
        }
        let magic = window & MAGIC_MASK;
        if magic != BLOCK_MAGIC && magic != END_MAGIC {
            continue;
        }
        let Some(crc) = bits32(input, bit) else {
            return Ok(false);
        };
        if magic == END_MAGIC {
            return Ok(crc == combined);
        }
        combined = combined.rotate_left(1) ^ crc;
        // Past the CRC; the next magic starts at least there.
        bit += 32;
        window = 0;
        filled = 0;
    }
    Ok(false)
}
