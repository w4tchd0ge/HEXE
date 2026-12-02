//! `affine-encode` and `affine-decode`: the affine cipher, `(a·x + b) mod 26`.
//!
//! A classical pen-and-paper cipher, written here from its definition and
//! CyberChef's description of its options: each ASCII letter (a = 0 … z =
//! 25) is mapped within its own case; every other byte passes through.
//! [`substitute`] is shared with `atbash`, which is the affine cipher with
//! `a = b = 25`.

use serde_json::Value;

use super::{invalid, typed, CHECK_EVERY};
use crate::ops::{ArgKind, ArgSpec, ArgsError, OpCx, OpError, OpGroup, OpSpec, Operation};

/// The largest `a` or `b` (both are used modulo 26; the bound only keeps the
/// argument a small number).
const MAX_COEFFICIENT: i64 = 1_000_000;

const ARGS: &[ArgSpec] = &[
    ArgSpec {
        key: "a",
        label: "a",
        help: "The multiplier: coprime to 26 (odd, not a multiple of 13)",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Int {
            min: 0,
            max: MAX_COEFFICIENT,
            default: 1,
        },
    },
    ArgSpec {
        key: "b",
        label: "b",
        help: "The shift added after multiplying",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Int {
            min: 0,
            max: MAX_COEFFICIENT,
            default: 0,
        },
    },
];

/// Registry entry for encoding.
pub(super) const ENCODE: OpSpec = OpSpec {
    id: "affine-encode",
    title: "Affine cipher encode",
    group: OpGroup::Crypto,
    help: "Encode letters as (a·x + b) mod 26",
    description: "The affine cipher: each ASCII letter, numbered a = 0 … z = 25, becomes the \
        letter (a·x + b) mod 26 in the same case. `a` must be coprime to 26 (odd and not a \
        multiple of 13), or two letters would encode alike. With a = 1 it is a Caesar shift by \
        b; with a = b = 25 it is Atbash. Every other byte, including the bytes of non-ASCII \
        characters and invalid UTF-8, passes through unchanged.",
    names: &["Affine Cipher Encode"],
    keywords: &["affine", "classical", "substitution", "monoalphabetic"],
    args: ARGS,
    build: build_encode,
    summary: None,
};

/// Registry entry for decoding.
pub(super) const DECODE: OpSpec = OpSpec {
    id: "affine-decode",
    title: "Affine cipher decode",
    group: OpGroup::Crypto,
    help: "Decode the affine cipher (a·x + b) mod 26",
    description: "Inverts the affine cipher: each ASCII letter y, numbered a = 0 … z = 25, \
        becomes a⁻¹·(y − b) mod 26 in the same case, where a⁻¹ is the inverse of `a` modulo 26. \
        `a` must be coprime to 26 (odd and not a multiple of 13), or it has no inverse. Every \
        other byte, including the bytes of non-ASCII characters and invalid UTF-8, passes \
        through unchanged.",
    names: &["Affine Cipher Decode"],
    keywords: &["affine", "classical", "substitution", "monoalphabetic"],
    args: ARGS,
    build: build_decode,
    summary: None,
};

/// A letter-for-letter substitution: `table[x]` is the number of the letter
/// that letter `x` becomes (both 0..26), the case kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Substitution {
    pub(super) id: &'static str,
    pub(super) table: [u8; 26],
}

/// `byte` through `table` when it is an ASCII letter, else unchanged.
fn map(table: &[u8; 26], byte: u8) -> u8 {
    let base = match byte {
        b'a'..=b'z' => b'a',
        b'A'..=b'Z' => b'A',
        _ => return byte,
    };
    let to = table.get(usize::from(byte - base)).copied().unwrap_or(0);
    base + to % 26
}

/// Applies `table` to every ASCII letter of `input`, checking for
/// cancellation every 64 KiB; the output is as long as the input.
pub(super) fn substitute(
    table: &[u8; 26],
    input: &[u8],
    cx: &OpCx<'_>,
) -> Result<Vec<u8>, OpError> {
    if input.len() > cx.limit {
        return Err(OpError::OutputTooLarge { limit: cx.limit });
    }
    let mut out = Vec::with_capacity(input.len());
    for chunk in input.chunks(CHECK_EVERY) {
        cx.check()?;
        out.extend(chunk.iter().map(|&b| map(table, b)));
    }
    Ok(out)
}

impl Operation for Substitution {
    fn id(&self) -> &str {
        self.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        substitute(&self.table, input, cx)
    }
}

/// The table of `x ↦ (a·x + b) mod 26`.
pub(super) fn affine_table(a: u8, b: u8) -> [u8; 26] {
    let mut table = [0u8; 26];
    for (x, slot) in (0u16..).zip(table.iter_mut()) {
        // a, b < 26 and x < 26: at most 25 · 25 + 25, no overflow.
        let y = (u16::from(a) * x + u16::from(b)) % 26;
        *slot = u8::try_from(y).unwrap_or(0);
    }
    table
}

/// `a` and `b` reduced modulo 26, or the reason `a` cannot be used.
fn coefficients(args: &Value) -> Result<(u8, u8), ArgsError> {
    let args = typed(ARGS, args)?;
    let reduce = |n: i64| u8::try_from(n.rem_euclid(26)).unwrap_or(0);
    let (a, b) = (reduce(args.int("a")), reduce(args.int("b")));
    // Coprime to 26 = 2 · 13: odd, and not 13 (a is reduced below 26).
    if a % 2 == 0 || a == 13 {
        return Err(invalid(
            "a",
            "must be coprime to 26 (odd and not a multiple of 13); otherwise two letters encode \
             alike and the cipher cannot be decoded",
        ));
    }
    Ok((a, b))
}

fn build_encode(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let (a, b) = coefficients(args)?;
    Ok(Box::new(Substitution {
        id: ENCODE.id,
        table: affine_table(a, b),
    }))
}

fn build_decode(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let (a, b) = coefficients(args)?;
    // The inverse permutation of the encoding table: a is coprime to 26,
    // so the table is a permutation of 0..26.
    let forward = affine_table(a, b);
    let mut table = [0u8; 26];
    for (x, &y) in (0u8..).zip(forward.iter()) {
        if let Some(slot) = table.get_mut(usize::from(y)) {
            *slot = x;
        }
    }
    Ok(Box::new(Substitution {
        id: DECODE.id,
        table,
    }))
}
