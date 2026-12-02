//! `lzma-encode`, `lzma-decode`: LZMA in the `.lzma` container (LZMA_alone,
//! what CyberChef's "LZMA Compress" / "LZMA Decompress" read and write, and
//! `lzma` of XZ Utils) or in the `.xz` container (LZMA2), with `lzma-rust2`.
//!
//! **Memory.** A stream header names a dictionary of up to 4 GiB. Decoding
//! goes only through `lzma-rust2`'s `new_mem_limit` constructors, and the
//! limit is the call's own memory budget ([`OpCx::memory`]: 8 MiB for a
//! scanner payload, 64 MiB for a sample run, 256 MiB in the workbench, the
//! workbench's figure where no profile applies), less the drain buffer. The
//! crate checks the header's dictionary plus probability tables against it
//! before allocating anything, so a stream that could need more than the
//! context allows is refused with a plain error, and what the decoder can
//! allocate never exceeds the budget the executor checked. (The window is
//! in fact grown with the decoded data, so it usually holds far less.) The
//! declared [`Cost::memory`] is the floor every stream needs, the largest
//! probability tables ([`LZMA_STATE`]), so the operation builds in every
//! profile.
//!
//! The encoder's dictionary is the preset's, cut down to the input's size
//! (rounded up to 2^n or 3 × 2^(n-1), at least 4 KiB), as XZ Utils does
//! for an input of known size: the output decodes the same anywhere, and a
//! small input never allocates a 64 MiB match finder.

use lzma_rust2::{LzmaOptions, LzmaReader, LzmaWriter, XzOptions, XzReader, XzWriter};
use serde_json::Value;

use super::stream::{
    compress_failed, decoder_cost, drain, encoder_cost, failed, feed, guarded, read_failed,
    CappedWriter, OUT_OF_MEMORY, STEP,
};
use crate::ops::{
    ArgKind, ArgSpec, Args, ArgsError, Choice, Cost, OpCx, OpError, OpGroup, OpSpec, Operation,
};
use crate::recipe::Profile;
use crate::transmuter::DecodeError;

/// The decoders' memory ceiling where no profile budget applies: the most
/// the cost model grants any one call (a workbench call's 256 MiB).
const MEMORY_CEILING: u64 = Profile::Workbench.budgets().memory;

/// The `lzma-rust2` memory limit for a call within `cx`, in KiB: the call's
/// memory budget (at most [`MEMORY_CEILING`]) less the drain buffer. A
/// stream whose dictionary and tables need more is refused before anything
/// is allocated.
fn mem_limit_kib(cx: &OpCx<'_>) -> u32 {
    let bytes = cx.memory.min(MEMORY_CEILING).saturating_sub(STEP as u64);
    u32::try_from(bytes / 1024).unwrap_or(u32::MAX)
}

/// The refusal for a stream that needs more memory than `cx` allows.
fn too_large(what: &str, cx: &OpCx<'_>) -> OpError {
    let mib = cx.memory.min(MEMORY_CEILING) / (1024 * 1024);
    failed(
        what,
        &format!("the stream's dictionary needs more than the {mib} MiB one call may use here"),
    )
}
/// What a decoder allocates up front: the literal probability tables
/// (`0x300 << (lc + lp)` 16-bit counters, 6 MiB at the format's largest
/// lc 8 and lp 4), the other tables and the 64 KiB input buffer.
const LZMA_STATE: u64 = 6 * 1024 * 1024 + 256 * 1024;
/// The smallest dictionary LZMA uses.
const MIN_DICT: u32 = 4096;

/// The `format` argument of both operations.
const FORMAT: ArgSpec<'static> = ArgSpec {
    key: "format",
    label: "Container",
    help: ".lzma (LZMA_alone, CyberChef's) or .xz (LZMA2)",
    secret: false,
    required: false,
    random_len: None,
    kind: ArgKind::Choice {
        choices: &[
            Choice {
                value: "lzma",
                label: ".lzma",
            },
            Choice {
                value: "xz",
                label: ".xz",
            },
        ],
        default: "lzma",
    },
};

const ENCODE_ARGS: &[ArgSpec] = &[
    FORMAT,
    ArgSpec {
        key: "level",
        label: "Preset",
        help: "XZ Utils preset 0 (fast) to 9 (best); 6 is xz's default",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Int {
            min: 0,
            max: 9,
            default: 6,
        },
    },
];

const DECODE_ARGS: &[ArgSpec] = &[FORMAT];

/// Registry entry for the compressor.
pub(super) const ENCODE: OpSpec = OpSpec {
    id: "lzma-encode",
    title: "LZMA compress",
    group: OpGroup::Compression,
    help: "Compress with LZMA (.lzma or .xz)",
    description: "Compresses the input with LZMA into a .lzma stream (LZMA_alone: \
                  props, dictionary size, an unknown-size field and an end marker, as \
                  `lzma` writes it) or an .xz stream (one LZMA2 block, CRC-64). The \
                  preset is XZ Utils' (0–9, default 6); CyberChef's modes 1–9 come from \
                  LZMA-JS and its default 7 has the same 8 MiB dictionary as preset 6. \
                  The dictionary is cut to the input's size. Output is valid and \
                  deterministic but not byte-identical to CyberChef's. Any bytes are \
                  accepted.",
    names: &["LZMA Compress"],
    keywords: &["lzma", "xz", "lzma2", "7z", "compression", "compress"],
    args: ENCODE_ARGS,
    build: build_encode,
    summary: None,
};

/// Registry entry for the decompressor.
pub(super) const DECODE: OpSpec = OpSpec {
    id: "lzma-decode",
    title: "LZMA decompress",
    group: OpGroup::Compression,
    help: "Decompress a .lzma or .xz stream",
    description: "Decompresses a .lzma stream (LZMA_alone, CyberChef's format) or an .xz \
                  stream (every block check verified; concatenated streams and stream \
                  padding read), up to the output cap. A stream whose dictionary and tables \
                  need more than one call may use is refused before anything is \
                  allocated: 256 MiB in the recipe view, 64 MiB in a sample run, 8 MiB \
                  in a scanner payload, which so refuses a default `xz -6` or `lzma -6` \
                  stream (8 MiB dictionary); below that the window grows only with the \
                  decoded data. Bytes after the end of a .lzma stream are \
                  ignored; in an .xz file they are an error.",
    names: &["LZMA Decompress"],
    keywords: &[
        "lzma",
        "xz",
        "lzma2",
        "7z",
        "compression",
        "decompress",
        "unxz",
    ],
    args: DECODE_ARGS,
    build: build_decode,
    summary: None,
};

/// The container.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Lzma,
    Xz,
}

impl Format {
    fn of(args: &Args) -> Format {
        if args.choice("format") == "xz" {
            Format::Xz
        } else {
            Format::Lzma
        }
    }

    fn name(self) -> &'static str {
        match self {
            Format::Lzma => "lzma",
            Format::Xz => "xz",
        }
    }
}

/// A built `lzma-encode`.
#[derive(Debug)]
struct LzmaEncode {
    format: Format,
    preset: u32,
}

/// A built `lzma-decode`.
#[derive(Debug)]
struct LzmaDecode {
    format: Format,
}

fn build_encode(raw: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = Args::parse(ENCODE_ARGS, raw)?;
    Ok(Box::new(LzmaEncode {
        format: Format::of(&args),
        preset: u32::try_from(args.int("level").clamp(0, 9)).unwrap_or(6),
    }))
}

fn build_decode(raw: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = Args::parse(DECODE_ARGS, raw)?;
    Ok(Box::new(LzmaDecode {
        format: Format::of(&args),
    }))
}

/// The dictionary for `input_len` bytes under a preset's `max`: the input's
/// size rounded up to 2^n or 3 × 2^(n-1) (the sizes LZMA2 can state), at
/// least 4 KiB, at most `max` (a power of two).
fn fit_dict(input_len: usize, max: u32) -> u32 {
    let want = u32::try_from(input_len).unwrap_or(u32::MAX).max(MIN_DICT);
    if want >= max {
        return max;
    }
    let pow = want.next_power_of_two();
    let three_halves = (pow / 4).saturating_mul(3);
    if three_halves >= want {
        three_halves
    } else {
        pow
    }
}

impl LzmaEncode {
    /// The encoder settings for an input of `input_len` bytes.
    fn options(&self, input_len: usize) -> LzmaOptions {
        let mut opts = LzmaOptions::with_preset(self.preset);
        opts.dict_size = fit_dict(input_len, opts.dict_size);
        opts
    }

    /// Compresses into `sink`.
    fn write(&self, sink: &mut CappedWriter, input: &[u8], cx: &OpCx<'_>) -> Result<(), OpError> {
        let opts = self.options(input.len());
        match self.format {
            Format::Lzma => {
                // Unknown size and an end marker, as `lzma` writes a stream.
                let mut enc = LzmaWriter::new_use_header(&mut *sink, &opts, None)
                    .map_err(|e| compress_failed(&e))?;
                feed(&mut enc, input, cx)?;
                enc.finish().map(drop).map_err(|e| compress_failed(&e))
            }
            Format::Xz => {
                let mut xz = XzOptions::with_preset(self.preset);
                xz.lzma_options = opts;
                let mut enc = XzWriter::new(&mut *sink, xz).map_err(|e| compress_failed(&e))?;
                feed(&mut enc, input, cx)?;
                enc.finish().map(drop).map_err(|e| compress_failed(&e))
            }
        }
    }
}

impl Operation for LzmaEncode {
    fn id(&self) -> &str {
        ENCODE.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let mut sink = CappedWriter::new(cx.limit, input.len() / 2 + 64);
        let result = guarded("lzma", || {
            self.write(&mut sink, input, cx)?;
            Ok(Vec::new())
        });
        sink.finish(result.map(drop))
    }

    fn cost(&self, input_len: usize) -> Cost {
        // The fast presets (0–3, hash chains) are several times cheaper than
        // the normal ones (binary trees and optimal parsing).
        let passes = if self.preset <= 3 { 64 } else { 512 };
        let kib = self.options(input_len).get_memory_usage();
        encoder_cost(input_len, passes, u64::from(kib).saturating_mul(1024))
    }
}

impl Operation for LzmaDecode {
    fn id(&self) -> &str {
        DECODE.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let what = self.format.name();
        if input.is_empty() {
            return Err(failed(what, &"empty input"));
        }
        let kib = mem_limit_kib(cx);
        let out_of_memory = std::cell::Cell::new(false);
        let result = guarded(what, || match self.format {
            Format::Lzma => {
                let reader = LzmaReader::new_mem_limit(input, kib, None).map_err(|e| {
                    out_of_memory.set(e.kind() == std::io::ErrorKind::OutOfMemory);
                    read_failed(what, &e)
                })?;
                drain(reader, what, cx)
            }
            Format::Xz => drain(XzReader::new_mem_limit(input, true, kib), what, cx),
        });
        match result {
            Err(_) if out_of_memory.get() => Err(too_large(what, cx)),
            // `drain` words the XZ reader's refusal through `read_failed`.
            Err(OpError::Decode(DecodeError::Decompress(m))) if m.ends_with(OUT_OF_MEMORY) => {
                Err(too_large(what, cx))
            }
            other => other,
        }
    }

    fn cost(&self, input_len: usize) -> Cost {
        // The floor; the decoder itself is held to the call's memory budget
        // at run (module doc).
        decoder_cost(input_len, LZMA_STATE)
    }
}
