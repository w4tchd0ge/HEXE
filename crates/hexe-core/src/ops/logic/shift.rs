//! `shift-left`, `shift-right`: shift the bits inside each byte.
//!
//! CyberChef's `Bit shift left` and `Bit shift right`, written here from
//! their description. Bits shifted out of a byte are lost (no carry into the
//! next byte). CyberChef's arithmetic right shift keeps the top bit of each
//! byte where it is and shifts the other seven; it does not copy the top
//! bit into the vacated positions, so for amounts above 1 it is not a sign
//! extension. HEXE gives the same answers, with two differences: the amount
//! of `shift-right` is bounded to 0..=7 as CyberChef bounds `shift-left`'s
//! (CyberChef accepts any number there and shifts by it modulo 32), and an
//! arithmetic shift by 0 leaves the byte as it is (CyberChef clears the top
//! bit).

use serde_json::Value;

use super::{map_bytes, typed};
use crate::ops::{ArgKind, ArgSpec, ArgsError, Choice, OpCx, OpError, OpGroup, OpSpec, Operation};

/// The amount argument both directions share.
const AMOUNT: ArgSpec = ArgSpec {
    key: "amount",
    label: "Amount",
    help: "Bits to shift each byte by, 0 to 7",
    secret: false,
    required: false,
    random_len: None,
    kind: ArgKind::Int {
        min: 0,
        max: 7,
        default: 1,
    },
};

const LEFT_ARGS: &[ArgSpec] = &[AMOUNT];

const RIGHT_ARGS: &[ArgSpec] = &[
    AMOUNT,
    ArgSpec {
        key: "mode",
        label: "Type",
        help: "Logical fills with zeros; arithmetic keeps the top bit",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice {
            choices: &[
                Choice {
                    value: "logical",
                    label: "Logical shift",
                },
                Choice {
                    value: "arithmetic",
                    label: "Arithmetic shift",
                },
            ],
            default: "logical",
        },
    },
];

/// Registry entry for `shift-left`.
pub(super) const LEFT: OpSpec = OpSpec {
    id: "shift-left",
    title: "Bit shift left",
    group: OpGroup::Logic,
    help: "Shift the bits of each byte left",
    description: "Shifts the bits of every byte towards the most significant end by the amount \
        (0 to 7), filling with zeros; the bits shifted out are lost, not carried into the next \
        byte (61 shifted by 1 is c2, 81 is 02). Works on bytes: the input need not be text.",
    names: &["Bit shift left"],
    keywords: &["bitwise", "shl", "multiply", "bits"],
    args: LEFT_ARGS,
    build: build_left,
    summary: None,
};

/// Registry entry for `shift-right`.
pub(super) const RIGHT: OpSpec = OpSpec {
    id: "shift-right",
    title: "Bit shift right",
    group: OpGroup::Logic,
    help: "Shift the bits of each byte right",
    description: "Shifts the bits of every byte towards the least significant end by the \
        amount (0 to 7); the bits shifted out are lost. A logical shift fills with zeros (c2 by \
        1 is 61). An arithmetic shift keeps the top bit of each byte where it is and fills \
        below it with zeros, as CyberChef does (aa by 1 is d5, f0 by 2 is bc): for an amount \
        of 1 that is a sign-extending shift, for larger amounts it is not. Works on bytes: the \
        input need not be text.",
    names: &["Bit shift right"],
    keywords: &[
        "bitwise",
        "shr",
        "sar",
        "logical",
        "arithmetic",
        "divide",
        "bits",
    ],
    args: RIGHT_ARGS,
    build: build_right,
    summary: None,
};

/// Which way, and how a right shift fills.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Direction {
    Left,
    RightLogical,
    RightArithmetic,
}

/// A built `shift-left` or `shift-right`.
#[derive(Debug, Clone, Copy)]
struct Shift {
    direction: Direction,
    /// Already bounded: 0..=7.
    amount: u32,
}

impl Shift {
    /// `byte` shifted.
    fn apply(self, byte: u8) -> u8 {
        // `amount` is at most 7, so no shift overflows.
        match self.direction {
            Direction::Left => byte << self.amount,
            Direction::RightLogical => byte >> self.amount,
            Direction::RightArithmetic => (byte >> self.amount) | (byte & 0x80),
        }
    }
}

/// The amount argument, bounded to 0..=7 by its spec.
fn amount(args: &crate::ops::Args) -> u32 {
    u32::try_from(args.int("amount")).map_or(0, |n| n.min(7))
}

fn build_left(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(LEFT_ARGS, args)?;
    Ok(Box::new(Shift {
        direction: Direction::Left,
        amount: amount(&args),
    }))
}

fn build_right(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(RIGHT_ARGS, args)?;
    let direction = match args.choice("mode") {
        "arithmetic" => Direction::RightArithmetic,
        _ => Direction::RightLogical,
    };
    Ok(Box::new(Shift {
        direction,
        amount: amount(&args),
    }))
}

impl Operation for Shift {
    fn id(&self) -> &str {
        match self.direction {
            Direction::Left => LEFT.id,
            Direction::RightLogical | Direction::RightArithmetic => RIGHT.id,
        }
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let shift = *self;
        map_bytes(input, cx, |_, b| shift.apply(b))
    }
}
