//! `rot13`: rotate ASCII letters (and optionally digits) by an amount.
//!
//! The options are CyberChef's (`ROT13`), written here from their
//! description: letters rotate within their own case by the amount modulo
//! 26, digits by the amount modulo 10.

use serde_json::Value;

use super::{typed, CHECK_EVERY};
use crate::ops::{ArgKind, ArgSpec, ArgsError, OpCx, OpError, OpGroup, OpSpec, Operation};

/// Largest rotation amount in either direction (any amount is reduced
/// modulo the alphabet; the bound only keeps the argument a small number).
pub(super) const MAX_AMOUNT: i64 = 1_000_000;

const ARGS: &[ArgSpec] = &[
    ArgSpec {
        key: "rotate_lower",
        label: "Rotate lower case",
        help: "Rotate a to z",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bool { default: true },
    },
    ArgSpec {
        key: "rotate_upper",
        label: "Rotate upper case",
        help: "Rotate A to Z",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bool { default: true },
    },
    ArgSpec {
        key: "rotate_numbers",
        label: "Rotate numbers",
        help: "Rotate 0 to 9 by the amount modulo 10",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bool { default: false },
    },
    ArgSpec {
        key: "amount",
        label: "Amount",
        help: "Places to rotate by; negative rotates backwards",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Int {
            min: -MAX_AMOUNT,
            max: MAX_AMOUNT,
            default: 13,
        },
    },
];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "rot13",
    title: "ROT13",
    group: OpGroup::Crypto,
    help: "Rotate letters by 13 (Caesar cipher, any amount)",
    description: "A Caesar substitution: rotates the ASCII letters a to z and A to Z within \
        their own case by the amount (13 by default, which is its own inverse), and optionally \
        the digits 0 to 9 by the amount modulo 10. A negative amount rotates backwards. Every \
        other byte, including the bytes of non-ASCII characters and invalid UTF-8, passes \
        through unchanged.",
    names: &[],
    keywords: &["rot", "rotate", "caesar", "substitution"],
    args: ARGS,
    build,
    summary: None,
};

/// A built `rot13`.
#[derive(Debug, Clone, Copy)]
struct Rot13 {
    lower: bool,
    upper: bool,
    numbers: bool,
    /// Already reduced: 0..26.
    letters_by: u8,
    /// Already reduced: 0..10.
    numbers_by: u8,
}

/// `amount` modulo `modulus` as a small non-negative number.
pub(super) fn reduce(amount: i64, modulus: u8) -> u8 {
    u8::try_from(amount.rem_euclid(i64::from(modulus))).unwrap_or(0)
}

/// `byte` rotated by `by` within the `len` bytes starting at `first`. The
/// caller passes a `byte` inside that range and a `by` below `len`.
pub(super) fn rotate(byte: u8, first: u8, len: u8, by: u8) -> u8 {
    // Both terms are below `len` (at most 94), so nothing overflows.
    first + (byte.saturating_sub(first) % len + by % len) % len
}

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(ARGS, args)?;
    let amount = args.int("amount");
    Ok(Box::new(Rot13 {
        lower: args.flag("rotate_lower"),
        upper: args.flag("rotate_upper"),
        numbers: args.flag("rotate_numbers"),
        letters_by: reduce(amount, 26),
        numbers_by: reduce(amount, 10),
    }))
}

impl Operation for Rot13 {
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
                b'A'..=b'Z' if self.upper => rotate(b, b'A', 26, self.letters_by),
                b'a'..=b'z' if self.lower => rotate(b, b'a', 26, self.letters_by),
                b'0'..=b'9' if self.numbers => rotate(b, b'0', 10, self.numbers_by),
                other => other,
            }));
        }
        Ok(out)
    }
}
