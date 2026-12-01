//! `gzip-decode`, `deflate-decode`: adapters over the Transmuter's capped
//! decompressors ([`Transform::GzipDecode`], [`Transform::DeflateDecode`];
//! output bounded by [`MAX_DECOMPRESSED_LEN`] before any recipe limit).
//!
//! [`MAX_DECOMPRESSED_LEN`]: crate::transmuter::MAX_DECOMPRESSED_LEN

use serde_json::Value;

use crate::transmuter::Transform;

use super::adapter::{Split, TransformOp};
use super::{parse_args, ArgsError, NoArgs, OpGroup, OpSpec, Operation};

/// Registry entry for gzip.
pub(super) const GZIP: OpSpec = OpSpec {
    id: "gzip-decode",
    title: "Gzip decompress",
    group: OpGroup::Compression,
    keywords: &["gunzip", "inflate", "compression", "decompress"],
    args: &[],
    build: |a| build("gzip-decode", Transform::GzipDecode, a),
    summary: None,
};

/// Registry entry for deflate (zlib-wrapped, else raw).
pub(super) const DEFLATE: OpSpec = OpSpec {
    id: "deflate-decode",
    title: "Deflate decompress",
    group: OpGroup::Compression,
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
