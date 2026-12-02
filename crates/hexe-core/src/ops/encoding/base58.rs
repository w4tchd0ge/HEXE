//! `base58-encode`, `base58-decode`: Base58 over the `bs58` crate, with the
//! Bitcoin, Ripple and Flickr alphabets or a custom one.
//!
//! Base58 treats the whole input as one big number, so the work is
//! quadratic in the input: the input is capped at [`MAX_INPUT`] and the
//! declared cost grows with the square of its length.

use serde_json::Value;

use crate::ops::{ArgKind, ArgSpec, ArgsError, Choice, Cost, OpCx, OpError, OpGroup, OpSpec};

use super::common::{
    bad_arg, check_out, custom_alphabet, expand_alphabet, flag, impl_operation, invalid, typed,
};
use crate::ops::Operation;

/// Largest input either direction accepts (the conversion is quadratic).
pub(super) const MAX_INPUT: usize = 16 * 1024;

const ALPHABET: ArgSpec = ArgSpec {
    key: "alphabet",
    label: "Alphabet",
    help: "Which 58 characters stand for the digits",
    secret: false,
    required: false,
    random_len: None,
    kind: ArgKind::Choice {
        choices: &[
            Choice {
                value: "bitcoin",
                label: "Bitcoin",
            },
            Choice {
                value: "ripple",
                label: "Ripple",
            },
            Choice {
                value: "flickr",
                label: "Flickr",
            },
        ],
        default: "bitcoin",
    },
};

const CUSTOM: ArgSpec = custom_alphabet(
    "58 distinct ASCII characters (a-z ranges allowed); replaces the alphabet choice",
);

const ENCODE_ARGS: &[ArgSpec] = &[ALPHABET, CUSTOM];

const DECODE_ARGS: &[ArgSpec] = &[
    ALPHABET,
    CUSTOM,
    flag(
        "remove_non_alphabet",
        "Remove non-alphabet characters",
        "Skip bytes outside the alphabet instead of failing on them",
        true,
    ),
];

/// Registry entry for encoding.
pub(super) const ENCODE: OpSpec = OpSpec {
    id: "base58-encode",
    help: "Encode bytes as Base58",
    description: "Writes the input as one big number in base 58 (leading zero bytes become the alphabet's first character), in the Bitcoin, Ripple or Flickr alphabet or a custom one. Any bytes are accepted, UTF-8 or not. The input may be at most 16 KiB: the conversion is quadratic.",
    title: "Base58 encode",
    group: OpGroup::Encoding,
    names: &["To Base58"],
    keywords: &["b58", "bitcoin", "ripple", "address"],
    args: ENCODE_ARGS,
    build: build_encode,
    summary: None,
};

/// Registry entry for decoding.
pub(super) const DECODE: OpSpec = OpSpec {
    id: "base58-decode",
    help: "Decode Base58 to bytes",
    description: "Reads Base58 text in the Bitcoin, Ripple or Flickr alphabet or a custom one. Bytes outside the alphabet (whitespace, non-UTF-8 bytes) are skipped, or refused with their offset when the removal is off. The input may be at most 16 KiB: the conversion is quadratic.",
    title: "Base58 decode",
    group: OpGroup::Encoding,
    names: &["From Base58"],
    keywords: &["b58", "bitcoin", "ripple", "address"],
    args: DECODE_ARGS,
    build: build_decode,
    summary: None,
};

/// The alphabet the arguments select.
fn alphabet(args: &crate::ops::Args) -> Result<bs58::Alphabet, ArgsError> {
    let custom = args.bytes("custom_alphabet");
    if !custom.is_empty() {
        let expanded = expand_alphabet(custom, 58)?;
        let array: [u8; 58] = expanded
            .try_into()
            .map_err(|_| bad_arg("custom_alphabet", "the alphabet must have 58 characters"))?;
        return bs58::Alphabet::new(&array)
            .map_err(|_| bad_arg("custom_alphabet", "not a usable Base58 alphabet"));
    }
    Ok(match args.choice("alphabet") {
        "ripple" => *bs58::Alphabet::RIPPLE,
        "flickr" => *bs58::Alphabet::FLICKR,
        _ => *bs58::Alphabet::BITCOIN,
    })
}

/// Quadratic cost: one unit per 64 digit steps.
fn quadratic(input_len: usize) -> Cost {
    let n = u64::try_from(input_len).unwrap_or(u64::MAX);
    Cost {
        work: (n.saturating_mul(n) / 64).saturating_add(Cost::linear(input_len).work),
        memory: 0,
    }
}

fn too_long() -> OpError {
    OpError::Refused("Base58 input is over 16 KiB".to_owned())
}

/// `base58-encode`, built.
#[derive(Debug, Clone)]
struct Encode {
    alphabet: bs58::Alphabet,
}

impl Encode {
    fn go(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        cx.check()?;
        if input.len() > MAX_INPUT {
            return Err(too_long());
        }
        let out = bs58::encode(input).with_alphabet(&self.alphabet).into_vec();
        check_out(out, cx)
    }

    fn cost_of(&self, input_len: usize) -> Cost {
        quadratic(input_len)
    }
}

impl_operation!(Encode, ENCODE, cost);

/// `base58-decode`, built.
#[derive(Debug, Clone)]
struct Decode {
    alphabet: bs58::Alphabet,
    /// Whether each byte is a character of the alphabet.
    member: [bool; 256],
    remove_non_alphabet: bool,
}

impl Decode {
    fn go(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        cx.check()?;
        let is_member = |b: &u8| self.member.get(usize::from(*b)).copied().unwrap_or(false);
        let text: std::borrow::Cow<'_, [u8]> = if self.remove_non_alphabet {
            // Count first, so an over-long input is never copied.
            if input.iter().filter(|b| is_member(b)).count() > MAX_INPUT {
                return Err(too_long());
            }
            input.iter().copied().filter(|b| is_member(b)).collect()
        } else {
            if input.len() > MAX_INPUT {
                return Err(too_long());
            }
            if let Some(offset) = input.iter().position(|b| !is_member(b)) {
                return Err(invalid(offset, "not a character of the Base58 alphabet"));
            }
            input.into()
        };
        let out = bs58::decode(text.as_ref())
            .with_alphabet(&self.alphabet)
            .into_vec()
            .map_err(|_| invalid(0, "not valid Base58"))?;
        check_out(out, cx)
    }

    fn cost_of(&self, input_len: usize) -> Cost {
        quadratic(input_len)
    }
}

impl_operation!(Decode, DECODE, cost);

fn build_encode(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(ENCODE_ARGS, args)?;
    Ok(Box::new(Encode {
        alphabet: alphabet(&args)?,
    }))
}

fn build_decode(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(DECODE_ARGS, args)?;
    let alphabet = alphabet(&args)?;
    let mut member = [false; 256];
    // The alphabet's own characters, read back by encoding each digit.
    for digit in 0u8..58 {
        // One byte below 58 encodes to exactly one character.
        for b in bs58::encode([digit]).with_alphabet(&alphabet).into_vec() {
            if let Some(slot) = member.get_mut(usize::from(b)) {
                *slot = true;
            }
        }
    }
    Ok(Box::new(Decode {
        alphabet,
        member,
        remove_non_alphabet: args.flag("remove_non_alphabet"),
    }))
}
