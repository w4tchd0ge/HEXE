//! `crc32`: the CRC-32 checksum (IEEE 802.3, as in zip, gzip and PNG) as
//! eight lower-case hex digits, through `crc32fast`.

use serde_json::Value;

use super::algo::{hex, read_args, CHUNK};
use crate::ops::{ArgsError, OpCx, OpError, OpGroup, OpSpec, Operation};

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "crc32",
    title: "CRC-32",
    group: OpGroup::Hashing,
    help: "CRC-32 checksum as 8 hex digits",
    description: "The CRC-32 checksum of the input bytes (the IEEE 802.3 polynomial used by \
                  zip, gzip and PNG; check value cbf43926) as eight lower-case hex digits. \
                  Other CRC variants are not offered. The input is summed as bytes, valid \
                  UTF-8 or not.",
    names: &["CRC-32", "CRC-32 Checksum", "CRC Checksum"],
    keywords: &["checksum", "crc", "hash", "zip", "gzip", "png"],
    args: &[],
    build,
    summary: None,
};

#[derive(Debug)]
struct Crc32;

impl Operation for Crc32 {
    fn id(&self) -> &str {
        "crc32"
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let mut hasher = crc32fast::Hasher::new();
        for chunk in input.chunks(CHUNK) {
            cx.check()?;
            hasher.update(chunk);
        }
        hex(&hasher.finalize().to_be_bytes(), cx.limit)
    }
}

fn build(raw: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    read_args(&[], raw)?;
    Ok(Box::new(Crc32))
}
