//! `rot47`: rotate the 94 printable ASCII characters `!` to `~` by an amount.
//!
//! The option is CyberChef's (`ROT47`), written here from its description.

use serde_json::Value;

use super::rot13::{reduce, rotate, MAX_AMOUNT};
use super::{typed, CHECK_EVERY};
use crate::ops::{ArgKind, ArgSpec, ArgsError, OpCx, OpError, OpGroup, OpSpec, Operation};

const ARGS: &[ArgSpec] = &[ArgSpec {
    key: "amount",
    label: "Amount",
    help: "Places to rotate by; negative rotates backwards",
    secret: false,
    required: false,
    random_len: None,
    kind: ArgKind::Int {
        min: -MAX_AMOUNT,
        max: MAX_AMOUNT,
        default: 47,
    },
}];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "rot47",
    title: "ROT47",
    group: OpGroup::Crypto,
    help: "Rotate printable ASCII by 47",
    description: "Rotates each of the 94 printable ASCII characters from `!` (0x21) to `~` \
        (0x7E) by the amount within that range (47 by default, which is its own inverse). A \
        negative amount rotates backwards. Space, control bytes, the bytes of non-ASCII \
        characters and invalid UTF-8 pass through unchanged.",
    names: &[],
    keywords: &["rot", "rotate", "caesar", "substitution"],
    args: ARGS,
    build,
    summary: None,
};

/// A built `rot47`; the amount is already reduced to 0..94.
#[derive(Debug, Clone, Copy)]
struct Rot47 {
    by: u8,
}

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(ARGS, args)?;
    Ok(Box::new(Rot47 {
        by: reduce(args.int("amount"), 94),
    }))
}

impl Operation for Rot47 {
    fn id(&self) -> &str {
        SPEC.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        // The output is exactly as long as the input.
        if input.len() > cx.limit {
            return Err(OpError::OutputTooLarge { limit: cx.limit });
        }
        let mut out = Vec::with_capacity(input.len());
        for chunk in input.chunks(CHECK_EVERY) {
            cx.check()?;
            out.extend(chunk.iter().map(|&b| match b {
                b'!'..=b'~' => rotate(b, b'!', 94, self.by),
                other => other,
            }));
        }
        Ok(out)
    }
}
