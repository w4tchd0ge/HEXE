//! `zlib-decode`: inflates a zlib stream (RFC 1950) and nothing else, with
//! CyberChef's "Zlib Inflate" options `start_index` and `verify`.
//!
//! The name "Zlib Inflate" resolved to `deflate-decode` (zlib, else raw)
//! before this operation existed; it resolves here now. Recipes store ids,
//! and `deflate-decode` keeps its id and behaviour, so every saved recipe
//! loads and runs as before.
//!
//! Like zlib.js (CyberChef), the header is checked (CM 8, a window of at
//! most 32 KiB, FCHECK, no preset dictionary) and, unless `verify` is set,
//! the Adler-32 trailer is not: a stream whose trailer is wrong or missing
//! still inflates. With `verify` the trailer must be present and match.

use flate2::read::{DeflateDecoder, ZlibDecoder};
use serde_json::Value;

use super::stream::{decoder_cost, drain, from_start, INFLATE_STATE, START_INDEX};
use crate::ops::{
    ArgKind, ArgSpec, Args, ArgsError, Cost, OpCx, OpError, OpGroup, OpSpec, Operation,
};

const ARGS: &[ArgSpec] = &[
    START_INDEX,
    ArgSpec {
        key: "verify",
        label: "Verify result",
        help: "Require the Adler-32 trailer to be present and to match",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bool { default: false },
    },
];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "zlib-decode",
    title: "Zlib inflate",
    group: OpGroup::Compression,
    help: "Decompress a zlib stream (RFC 1950)",
    description: "Decompresses a zlib stream (RFC 1950), up to the output cap, \
                  starting at the start index. The header must be valid (deflate, \
                  FCHECK, no preset dictionary). As in CyberChef, the Adler-32 trailer \
                  is only checked with Verify; bytes after the end of the stream are \
                  ignored. For HTTP \"deflate\" bodies, which may be zlib or raw, use \
                  Deflate decompress.",
    // Not "Zlib Inflate": that name meant `deflate-decode` before this
    // operation existed, and a recipe naming it must keep its meaning.
    names: &["Zlib Inflate (strict)"],
    keywords: &["zlib", "inflate", "compression", "decompress"],
    args: ARGS,
    build,
    summary: None,
};

/// A built `zlib-decode`.
#[derive(Debug)]
struct ZlibDecode {
    start: usize,
    verify: bool,
}

fn build(raw: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = Args::parse(ARGS, raw)?;
    Ok(Box::new(ZlibDecode {
        start: usize::try_from(args.int("start_index")).unwrap_or(usize::MAX),
        verify: args.flag("verify"),
    }))
}

/// Checks the two-byte zlib header (RFC 1950 §2.2) at `offset`.
fn check_header(data: &[u8], offset: usize) -> Result<(), OpError> {
    let invalid = |message: &str| OpError::Invalid {
        offset,
        message: format!("zlib: {message}"),
    };
    let (Some(&cmf), Some(&flg)) = (data.first(), data.get(1)) else {
        return Err(invalid("the two-byte header is missing"));
    };
    if cmf & 0x0f != 8 {
        return Err(invalid("compression method is not deflate"));
    }
    if cmf >> 4 > 7 {
        return Err(invalid("window size over 32 KiB"));
    }
    if (u16::from(cmf) << 8 | u16::from(flg)) % 31 != 0 {
        return Err(invalid("header check (FCHECK) fails"));
    }
    if flg & 0x20 != 0 {
        return Err(invalid("a preset dictionary is not supported"));
    }
    Ok(())
}

impl Operation for ZlibDecode {
    fn id(&self) -> &str {
        SPEC.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let data = from_start(input, self.start)?;
        check_header(data, self.start)?;
        if self.verify {
            drain(ZlibDecoder::new(data), "zlib", cx)
        } else {
            drain(
                DeflateDecoder::new(data.get(2..).unwrap_or_default()),
                "zlib",
                cx,
            )
        }
    }

    fn cost(&self, input_len: usize) -> Cost {
        decoder_cost(input_len, INFLATE_STATE)
    }
}
