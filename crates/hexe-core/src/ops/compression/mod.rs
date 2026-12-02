//! Compression operations: gzip, zlib and raw DEFLATE both ways, bzip2
//! decompression, LZMA / XZ and LZ4 (frame format) both ways.
//!
//! One module per operation (or per codec family); [`CATALOG`] lists them
//! in catalog order. Every decoder streams into the step's output cap
//! (`stream::drain`) and declares the memory it holds, so a decompression
//! bomb stops at the cap and an oversized dictionary is refused before it
//! is allocated.

mod bzip2_decode;
mod decompress;
mod flate_encode;
mod lz4;
mod lzma;
mod stream;
mod zlib_decode;

#[cfg(test)]
mod tests;

use super::OpSpec;

/// The built-in operations of this group, in catalog order.
pub(super) const CATALOG: &[OpSpec] = &[
    decompress::GZIP,
    flate_encode::GZIP,
    flate_encode::ZLIB,
    zlib_decode::SPEC,
    decompress::DEFLATE,
    flate_encode::DEFLATE,
    bzip2_decode::SPEC,
    lzma::ENCODE,
    lzma::DECODE,
    lz4::ENCODE,
    lz4::DECODE,
];
