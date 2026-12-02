//! `remove-null-bytes`: delete every `0x00` byte from the input.

use serde_json::Value;

use super::remove_whitespace::without;
use crate::ops::{Args, ArgsError, OpCx, OpError, OpGroup, OpSpec, Operation};

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "remove-null-bytes",
    title: "Remove null bytes",
    group: OpGroup::Text,
    help: "Delete every 0x00 byte",
    description: "Removes all null bytes (0x00) from the input, for example to read UTF-16 text of ASCII characters as plain text. Every other byte, valid UTF-8 or not, passes through.",
    names: &[],
    keywords: &["nul", "zero", "0x00", "strip", "utf-16"],
    args: &[],
    build,
    summary: None,
};

/// A built `remove-null-bytes`.
#[derive(Debug, Clone, Copy)]
struct RemoveNullBytes;

fn build(raw: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    Args::parse(&[], raw)?;
    Ok(Box::new(RemoveNullBytes))
}

impl Operation for RemoveNullBytes {
    fn id(&self) -> &str {
        SPEC.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        without(input, &[0], cx)
    }
}
