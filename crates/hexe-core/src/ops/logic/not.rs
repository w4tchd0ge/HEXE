//! `not`: invert every bit of every byte.
//!
//! CyberChef's `NOT`, written here from its description; it takes no
//! argument.

use serde_json::Value;

use super::{map_bytes, typed};
use crate::ops::{ArgSpec, ArgsError, OpCx, OpError, OpGroup, OpSpec, Operation};

const ARGS: &[ArgSpec] = &[];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "not",
    title: "NOT",
    group: OpGroup::Logic,
    help: "Invert every bit of each byte",
    description: "Replaces every byte with its bitwise inverse (00 becomes ff, 0f becomes f0), \
        which is also 255 minus the byte. Running it twice gives the input back. Works on \
        bytes: the input need not be text.",
    names: &[],
    keywords: &[
        "bitwise",
        "invert",
        "inverse",
        "complement",
        "negate",
        "flip bits",
    ],
    args: ARGS,
    build,
    summary: None,
};

/// A built `not`.
#[derive(Debug, Clone, Copy)]
struct Not;

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    typed(ARGS, args)?;
    Ok(Box::new(Not))
}

impl Operation for Not {
    fn id(&self) -> &str {
        SPEC.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        map_bytes(input, cx, |_, b| !b)
    }
}
