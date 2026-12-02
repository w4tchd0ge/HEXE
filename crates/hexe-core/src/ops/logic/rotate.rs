//! `rotate-left`, `rotate-right`: rotate the bits of each byte, or of the
//! whole input.
//!
//! CyberChef's `Rotate left` and `Rotate right`, written here from their
//! description. Without carry every byte rotates on its own; with carry the
//! input rotates as one bit string, the bits leaving a byte entering its
//! neighbour and those leaving one end entering the other. Either way only
//! the amount modulo 8 matters. Differences: a negative amount is refused
//! (CyberChef ignores it without carry and gives a meaningless result with
//! it), and an empty input stays empty with carry (CyberChef's
//! `Rotate right` with carry returns one zero byte for it).

use serde_json::Value;

use super::{map_bytes, typed};
use crate::ops::{ArgKind, ArgSpec, ArgsError, OpCx, OpError, OpGroup, OpSpec, Operation};

/// Largest amount (only the amount modulo 8 matters; the bound only keeps
/// the argument a small number).
const MAX_AMOUNT: i64 = 1_000_000;

const ARGS: &[ArgSpec] = &[
    ArgSpec {
        key: "amount",
        label: "Amount",
        help: "Bits to rotate by; only the amount modulo 8 matters",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Int {
            min: 0,
            max: MAX_AMOUNT,
            default: 1,
        },
    },
    ArgSpec {
        key: "carry",
        label: "Carry through",
        help: "Rotate the input as one bit string across byte boundaries",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bool { default: false },
    },
];

/// Registry entry for `rotate-left`.
pub(super) const LEFT: OpSpec = OpSpec {
    id: "rotate-left",
    title: "Rotate left",
    group: OpGroup::Logic,
    help: "Rotate the bits of each byte left",
    description: "Rotates the bits of every byte towards the most significant end by the \
        amount modulo 8, the top bits coming back in at the bottom (61 by 1 is c2, 81 by 1 is \
        03). With carry through, the input rotates as one bit string instead: the top bits of \
        each byte move into the byte before it, and those of the first byte into the last. \
        Rotate right by the same amount undoes it. Works on bytes: the input need not be text.",
    names: &[],
    keywords: &["bitwise", "rol", "circular shift", "carry", "bits"],
    args: ARGS,
    build: build_left,
    summary: None,
};

/// Registry entry for `rotate-right`.
pub(super) const RIGHT: OpSpec = OpSpec {
    id: "rotate-right",
    title: "Rotate right",
    group: OpGroup::Logic,
    help: "Rotate the bits of each byte right",
    description: "Rotates the bits of every byte towards the least significant end by the \
        amount modulo 8, the bottom bits coming back in at the top (61 by 1 is b0). With carry \
        through, the input rotates as one bit string instead: the bottom bits of each byte \
        move into the byte after it, and those of the last byte into the first. Rotate left by \
        the same amount undoes it. Works on bytes: the input need not be text.",
    names: &[],
    keywords: &["bitwise", "ror", "circular shift", "carry", "bits"],
    args: ARGS,
    build: build_right,
    summary: None,
};

/// A built `rotate-left` or `rotate-right`.
#[derive(Debug, Clone, Copy)]
struct Rotate {
    left: bool,
    /// Already reduced: 0..8.
    amount: u32,
    carry: bool,
}

fn build(left: bool, args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(ARGS, args)?;
    let amount = u32::try_from(args.int("amount").rem_euclid(8)).unwrap_or(0);
    Ok(Box::new(Rotate {
        left,
        amount,
        carry: args.flag("carry"),
    }))
}

fn build_left(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    build(true, args)
}

fn build_right(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    build(false, args)
}

impl Operation for Rotate {
    fn id(&self) -> &str {
        if self.left {
            LEFT.id
        } else {
            RIGHT.id
        }
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let n = self.amount;
        if !self.carry || n == 0 {
            return if self.left {
                map_bytes(input, cx, |_, b| b.rotate_left(n))
            } else {
                map_bytes(input, cx, |_, b| b.rotate_right(n))
            };
        }
        // 1 <= n <= 7 from here, so neither shift overflows. The neighbour
        // index wraps around the input; `input` is not empty wherever `f`
        // is called, so `len` is at least 1.
        let len = input.len();
        if self.left {
            map_bytes(input, cx, |i, b| {
                let next = input.get((i + 1) % len).copied().unwrap_or(0);
                (b << n) | (next >> (8 - n))
            })
        } else {
            map_bytes(input, cx, |i, b| {
                let prev = input.get((i + len - 1) % len).copied().unwrap_or(0);
                (b >> n) | (prev << (8 - n))
            })
        }
    }
}
