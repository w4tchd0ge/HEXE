//! `lz4-encode`, `lz4-decode`: the LZ4 frame format (lz4_Frame_format.md,
//! magic 04 22 4D 18) with `lz4_flex`.
//!
//! The compressor writes what CyberChef's (lz4js) writes for the default
//! block size: FLG 0x40 (version 01, linked blocks, no checksums, no content
//! size), BD with a 4 MiB maximum block, then the blocks and the end mark.
//! An incompressible block is stored (high bit of its size set).
//!
//! Untrusted input is only ever read through `frame::FrameDecoder` (never
//! the block API with a size prefix taken from the input). It reserves
//! buffers from each frame header's maximum block size (three times 4 MiB
//! for a linked frame, two times 8 MiB for a legacy one), and a block
//! header of four bytes makes it zero-fill as much as the size it names
//! before reading the block, so a dozen bytes of input can make it hold
//! megabytes. The decoder therefore declares that worst case for any input
//! (TX-INT2): a sample run or the workbench decodes LZ4, a scanner
//! payload's 8 MiB a call refuses it with a memory error.

use lz4_flex::frame::{BlockMode, BlockSize, FrameDecoder, FrameEncoder, FrameInfo};
use serde_json::Value;

use super::stream::{
    compress_failed, decoder_cost, drain_into, encoder_cost, failed, feed, guarded, CappedWriter,
    STEP,
};
use crate::ops::{
    parse_args, ArgKind, ArgSpec, Args, ArgsError, Capped, Choice, Cost, NoArgs, OpCx, OpError,
    OpGroup, OpSpec, Operation,
};

/// The history a linked block may reach back into.
const WINDOW: u64 = 64 * 1024;
/// The decoder's worst case: a legacy frame's 8 MiB blocks (input and
/// output buffers), or a linked 4 MiB frame (2 × 4 MiB + the window of
/// output, 4 MiB of input), whichever is larger, plus small state.
const DECODE_STATE: u64 = 16 * 1024 * 1024 + STATE;
/// Fixed state of either direction: the hash table or the history window,
/// the frame header, small buffers.
const STATE: u64 = 128 * 1024;

const ENCODE_ARGS: &[ArgSpec] = &[ArgSpec {
    key: "block_size",
    label: "Block size",
    help: "Largest block; 4 MiB is CyberChef's (the BD byte)",
    secret: false,
    required: false,
    random_len: None,
    kind: ArgKind::Choice {
        choices: &[
            Choice {
                value: "64kib",
                label: "64 KiB",
            },
            Choice {
                value: "256kib",
                label: "256 KiB",
            },
            Choice {
                value: "1mib",
                label: "1 MiB",
            },
            Choice {
                value: "4mib",
                label: "4 MiB",
            },
        ],
        default: "4mib",
    },
}];

/// Registry entry for the compressor.
pub(super) const ENCODE: OpSpec = OpSpec {
    id: "lz4-encode",
    title: "LZ4 compress",
    group: OpGroup::Compression,
    help: "Compress to an LZ4 frame",
    description: "Compresses the input to one LZ4 frame (the LZ4 frame format): linked \
                  blocks, no checksums and no content size, as CyberChef writes it; with \
                  the default 4 MiB block size a short input gives CyberChef's bytes. \
                  Memory follows the input, up to three blocks (a smaller block size \
                  holds less for a large input). Any bytes are accepted.",
    names: &["LZ4 Compress"],
    keywords: &["lz4", "compression", "compress", "frame"],
    args: ENCODE_ARGS,
    build: build_encode,
    summary: None,
};

/// Registry entry for the decompressor.
pub(super) const DECODE: OpSpec = OpSpec {
    id: "lz4-decode",
    title: "LZ4 decompress",
    group: OpGroup::Compression,
    help: "Decompress LZ4 frames",
    description: "Decompresses LZ4 frames (the LZ4 frame format; also the legacy \
                  format), one after another, up to the output cap. Block and content \
                  checksums and the content size are checked when the frame has them. \
                  A frame that stops between blocks (or inside a block's size field) is \
                  read as ended there; one cut inside block data is an error, and so is \
                  anything that is not a frame (skippable frames, a dictionary id, \
                  trailing bytes, except exactly four, which are ignored). Memory follows \
                  the frame and block headers, not the input's length: a frame of 4 MiB \
                  blocks holds about 12 MiB, a legacy one 16 MiB, so the decoder counts \
                  16 MiB for any input and a scanner payload (8 MiB a call) refuses it.",
    names: &["LZ4 Decompress"],
    keywords: &["lz4", "compression", "decompress", "frame"],
    args: &[],
    build: build_decode,
    summary: None,
};

/// A built `lz4-encode`.
#[derive(Debug)]
struct Lz4Encode {
    block: BlockSize,
}

/// A built `lz4-decode`.
#[derive(Debug)]
struct Lz4Decode;

fn build_encode(raw: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = Args::parse(ENCODE_ARGS, raw)?;
    let block = match args.choice("block_size") {
        "64kib" => BlockSize::Max64KB,
        "256kib" => BlockSize::Max256KB,
        "1mib" => BlockSize::Max1MB,
        _ => BlockSize::Max4MB,
    };
    Ok(Box::new(Lz4Encode { block }))
}

fn build_decode(raw: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let NoArgs {} = parse_args(&[], raw)?;
    Ok(Box::new(Lz4Decode))
}

impl Lz4Encode {
    /// The maximum block size in bytes.
    fn block_len(&self) -> u64 {
        match self.block {
            BlockSize::Max64KB => 64 << 10,
            BlockSize::Max256KB => 256 << 10,
            BlockSize::Max1MB => 1 << 20,
            _ => 4 << 20,
        }
    }
}

impl Operation for Lz4Encode {
    fn id(&self) -> &str {
        ENCODE.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let mut sink = CappedWriter::new(cx.limit, input.len() / 2 + 64);
        let info = FrameInfo::new()
            .block_size(self.block)
            .block_mode(BlockMode::Linked)
            .block_checksums(false)
            .content_checksum(false);
        let result = guarded("lz4", || {
            let mut enc = FrameEncoder::with_frame_info(info, &mut sink);
            feed(&mut enc, input, cx)?;
            enc.finish().map_err(|e| compress_failed(&e))?;
            Ok(Vec::new())
        });
        sink.finish(result.map(drop))
    }

    fn cost(&self, input_len: usize) -> Cost {
        // Buffers are reserved for whole blocks but only filled with what
        // the input gives: up to two blocks and the window of input copied
        // in, one block of compressed output; plus the 16 KiB hash table.
        let block = self.block_len();
        let n = u64::try_from(input_len).unwrap_or(u64::MAX);
        let copied = n.min(block.saturating_mul(2).saturating_add(WINDOW));
        let packed = n.min(block).saturating_add(n.min(block) / 255 + 16);
        let memory = copied.saturating_add(packed).saturating_add(STATE);
        encoder_cost(input_len, 2, memory)
    }
}

impl Operation for Lz4Decode {
    fn id(&self) -> &str {
        DECODE.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        if input.is_empty() {
            return Err(failed("lz4", &"empty input"));
        }
        guarded("lz4", || {
            let mut out = Capped::new(cx.limit, STEP);
            let mut rest = input;
            // `FrameDecoder` reads frames one after another, but an empty
            // frame reads as the end of everything: start a new decoder on
            // what it left until the input is used up. It reads the slice
            // unbuffered, so what it hands back is exactly the unread rest.
            while !rest.is_empty() {
                let before = rest.len();
                let mut dec = FrameDecoder::new(rest);
                drain_into(&mut dec, &mut out, "lz4", cx)?;
                rest = dec.into_inner();
                if rest.len() == before {
                    return Err(failed("lz4", &"bytes after the last frame"));
                }
            }
            Ok(out.into_inner())
        })
    }

    fn cost(&self, input_len: usize) -> Cost {
        // The buffers follow the frame and block headers, not the input's
        // length (module doc): any input may need the worst case. No input
        // needs only the state (it is refused before any decoder exists).
        let held = if input_len == 0 { STATE } else { DECODE_STATE };
        decoder_cost(input_len, held)
    }
}
