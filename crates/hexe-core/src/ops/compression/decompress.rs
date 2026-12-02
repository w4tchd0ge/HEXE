//! `gzip-decode`, `deflate-decode`: adapters over the Transmuter's capped
//! decompressors ([`Transform::GzipDecode`], [`Transform::DeflateDecode`];
//! output bounded by [`MAX_DECOMPRESSED_LEN`] before any recipe limit).
//!
//! [`MAX_DECOMPRESSED_LEN`]: crate::transmuter::MAX_DECOMPRESSED_LEN

use serde_json::Value;

use crate::transmuter::Transform;

use crate::ops::adapter::{Split, TransformOp};
use crate::ops::{parse_args, ArgsError, NoArgs, OpGroup, OpSpec, Operation};

/// Registry entry for gzip.
pub(super) const GZIP: OpSpec = OpSpec {
    id: "gzip-decode",
    help: "Decompress gzip data",
    description: "Decompresses a gzip stream (RFC 1952), up to the output cap.",
    title: "Gzip decompress",
    group: OpGroup::Compression,
    names: &["Gunzip"],
    keywords: &["gunzip", "inflate", "compression", "decompress"],
    args: &[],
    build: |a| build("gzip-decode", Transform::GzipDecode, a),
    summary: None,
};

/// Registry entry for deflate (zlib-wrapped, else raw).
pub(super) const DEFLATE: OpSpec = OpSpec {
    id: "deflate-decode",
    help: "Decompress deflate data",
    description:
        "Decompresses zlib-wrapped (RFC 1950) or raw (RFC 1951) deflate data, up to the output cap.",
    title: "Deflate decompress",
    group: OpGroup::Compression,
    // "Zlib Inflate" moved to `zlib-decode` (zlib only, as CyberChef).
    // "Zlib Inflate" stays here (TX-T2R): written by hand in a recipe or
    // by the Apprentice it has always meant this zlib-then-raw inflater;
    // the strict zlib-only `zlib-decode` has its own name.
    names: &["Raw Inflate", "Zlib Inflate"],
    keywords: &["zlib", "inflate", "compression", "decompress"],
    args: &[],
    build: |a| build("deflate-decode", Transform::DeflateDecode, a),
    summary: None,
};

/// The adapter for a decompressor.
pub(super) fn op(id: &'static str, transform: Transform) -> TransformOp {
    TransformOp::new(id, transform, Split::No)
}

fn build(
    id: &'static str,
    transform: Transform,
    args: &Value,
) -> Result<Box<dyn Operation>, ArgsError> {
    let NoArgs {} = parse_args(&[], args)?;
    Ok(Box::new(op(id, transform)))
}
