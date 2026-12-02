//! `base85-encode`, `base85-decode`: Base85 in four-byte groups, written
//! here (no crate): the Ascii85 alphabet (`!`–`u`, with `z` for an all-zero
//! group and optional `<~ ~>` delimiters), Z85 (ZeroMQ RFC 32), the
//! RFC 1924 character set, or a custom alphabet.
//!
//! A final group of `n < 4` bytes is written as `n + 1` characters in every
//! alphabet (Ascii85's rule).

use serde_json::Value;

use crate::ops::{
    ArgKind, ArgSpec, Args, ArgsError, ByteFormat, Choice, OpCx, OpError, OpGroup, OpSpec,
    Operation,
};

use super::common::{
    custom_alphabet, expand_alphabet, flag, impl_operation, invalid, reverse_table, typed, Out,
};

/// Ascii85: the 85 characters from `!` to `u`.
const STANDARD: &[u8; 85] =
    b"!\"#$%&'()*+,-./0123456789:;<=>?@ABCDEFGHIJKLMNOPQRSTUVWXYZ[\\]^_`abcdefghijklmnopqrstu";
/// Z85 (ZeroMQ RFC 32).
const Z85: &[u8; 85] =
    b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ.-:+=^!/*?&<>()[]{}@%$#";
/// The RFC 1924 character set.
const IPV6: &[u8; 85] =
    b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz!#$%&()*+-;<=>?@^_`{|}~";

const ALPHABET: ArgSpec = ArgSpec {
    key: "alphabet",
    label: "Alphabet",
    help: "Which 85 characters stand for the digits",
    secret: false,
    required: false,
    random_len: None,
    kind: ArgKind::Choice {
        choices: &[
            Choice {
                value: "standard",
                label: "Standard (Ascii85)",
            },
            Choice {
                value: "z85",
                label: "Z85 (ZeroMQ)",
            },
            Choice {
                value: "ipv6",
                label: "IPv6 (RFC 1924)",
            },
        ],
        default: "standard",
    },
};

const CUSTOM: ArgSpec = custom_alphabet(
    "85 distinct ASCII characters (a-z ranges allowed); replaces the alphabet choice",
);

const ENCODE_ARGS: &[ArgSpec] = &[
    ALPHABET,
    CUSTOM,
    flag(
        "include_delimiter",
        "Include delimiter",
        "Wrap the output in <~ and ~>",
        false,
    ),
];

const DECODE_ARGS: &[ArgSpec] = &[
    ALPHABET,
    CUSTOM,
    flag(
        "remove_non_alphabet",
        "Remove non-alphabet characters",
        "Skip bytes outside the alphabet instead of failing on them",
        true,
    ),
    ArgSpec {
        key: "zero_group",
        label: "All-zero group character",
        help: "One character that stands for four zero bytes; empty for none. Ignored when the alphabet contains it",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bytes {
            max: 1,
            formats: &[ByteFormat::Utf8, ByteFormat::Escaped, ByteFormat::Hex],
            default_format: ByteFormat::Utf8,
            default: "z",
        },
    },
];

/// Registry entry for encoding.
pub(super) const ENCODE: OpSpec = OpSpec {
    id: "base85-encode",
    help: "Encode bytes as Base85",
    description: "Writes each four bytes as five characters of the Ascii85, Z85 (ZeroMQ RFC 32) or RFC 1924 alphabet, or a custom one; a final group of n bytes becomes n + 1 characters. With the standard alphabet a full group of four zero bytes is written as z. Any bytes are accepted, UTF-8 or not.",
    title: "Base85 encode",
    group: OpGroup::Encoding,
    names: &["To Base85"],
    keywords: &["ascii85", "z85", "b85", "adobe", "zeromq"],
    args: ENCODE_ARGS,
    build: build_encode,
    summary: None,
};

/// Registry entry for decoding.
pub(super) const DECODE: OpSpec = OpSpec {
    id: "base85-decode",
    help: "Decode Base85 to bytes",
    description: "Reads Base85 text in the Ascii85, Z85 or RFC 1924 alphabet or a custom one. Surrounding <~ ~> delimiters are dropped; bytes outside the alphabet (whitespace, non-UTF-8 bytes) are skipped, or refused with their offset when the removal is off. The all-zero group character stands for four zero bytes. A group over 2^32 wraps, as CyberChef's does.",
    title: "Base85 decode",
    group: OpGroup::Encoding,
    names: &["From Base85"],
    keywords: &["ascii85", "z85", "b85", "adobe", "zeromq"],
    args: DECODE_ARGS,
    build: build_decode,
    summary: None,
};

/// The alphabet the arguments select, and whether it is the standard one.
fn alphabet(args: &Args) -> Result<(Vec<u8>, bool), ArgsError> {
    let custom = args.bytes("custom_alphabet");
    if !custom.is_empty() {
        let expanded = expand_alphabet(custom, 85)?;
        let standard = expanded == STANDARD;
        return Ok((expanded, standard));
    }
    Ok(match args.choice("alphabet") {
        "z85" => (Z85.to_vec(), false),
        "ipv6" => (IPV6.to_vec(), false),
        _ => (STANDARD.to_vec(), true),
    })
}

/// `base85-encode`, built.
#[derive(Debug, Clone)]
struct Encode {
    alphabet: Vec<u8>,
    /// Write a full all-zero group as `z` (the standard alphabet only).
    zero_group: bool,
    include_delimiter: bool,
}

impl Encode {
    fn go(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let mut out = Out::new(cx, input.len() / 4 * 5 + 9);
        if input.is_empty() {
            return Ok(out.finish());
        }
        if self.include_delimiter {
            out.push(b"<~")?;
        }
        for group in input.chunks(4) {
            let mut block = [0u8; 4];
            for (slot, b) in block.iter_mut().zip(group) {
                *slot = *b;
            }
            let mut value = u32::from_be_bytes(block);
            if self.zero_group && value == 0 && group.len() == 4 {
                out.byte(b'z')?;
                continue;
            }
            let mut digits = [0u8; 5];
            for slot in digits.iter_mut().rev() {
                // `value % 85` is below 85, the alphabet's length.
                *slot = self
                    .alphabet
                    .get((value % 85) as usize)
                    .copied()
                    .unwrap_or(b'?');
                value /= 85;
            }
            out.push(digits.get(..group.len() + 1).unwrap_or(&digits))?;
        }
        if self.include_delimiter {
            out.push(b"~>")?;
        }
        Ok(out.finish())
    }
}

impl_operation!(Encode, ENCODE);

/// `base85-decode`, built.
#[derive(Debug, Clone)]
struct Decode {
    digit: [Option<u8>; 256],
    remove_non_alphabet: bool,
    zero_group: Option<u8>,
}

/// `text` without a surrounding `<~` … `~>` (at least one byte between,
/// none of them a line break).
fn unwrap_delimiters(text: &[u8]) -> (usize, &[u8]) {
    let inner = text
        .strip_prefix(b"<~")
        .and_then(|rest| rest.strip_suffix(b"~>"));
    match inner {
        Some(inner) if !inner.is_empty() && !inner.iter().any(|b| matches!(b, b'\n' | b'\r')) => {
            (2, inner)
        }
        _ => (0, text),
    }
}

impl Decode {
    fn digit(&self, b: u8) -> Option<u8> {
        self.digit.get(usize::from(b)).copied().flatten()
    }

    fn go(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let (mut base, mut text) = unwrap_delimiters(input);
        let filtered: Vec<u8>;
        if self.remove_non_alphabet {
            // `~` stays so that delimiters behind stray bytes are still found.
            filtered = text
                .iter()
                .copied()
                .filter(|&b| b == b'~' || Some(b) == self.zero_group || self.digit(b).is_some())
                .collect();
            cx.check()?;
            // Offsets below are into the filtered text from here on.
            (base, text) = unwrap_delimiters(&filtered);
        }
        let mut out = Out::new(cx, text.len() / 5 * 4 + 4);
        let mut i = 0;
        while let Some(&first) = text.get(i) {
            if Some(first) == self.zero_group {
                out.push(&[0, 0, 0, 0])?;
                i += 1;
                continue;
            }
            let group = text.get(i..(i + 5).min(text.len())).unwrap_or_default();
            let mut value: u64 = 0;
            for k in 0..5 {
                let d = match group.get(k) {
                    Some(&b) => self.digit(b).ok_or_else(|| {
                        invalid(base + i + k, "not a character of the Base85 alphabet")
                    })?,
                    // A short final group is padded with the highest digit.
                    None => 84,
                };
                value = value * 85 + u64::from(d);
            }
            // Deliberately the low 32 bits: an over-large group wraps.
            let bytes = (value as u32).to_be_bytes();
            out.push(bytes.get(..group.len().saturating_sub(1)).unwrap_or(&bytes))?;
            i += group.len();
        }
        Ok(out.finish())
    }
}

impl_operation!(Decode, DECODE);

fn build_encode(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(ENCODE_ARGS, args)?;
    let (alphabet, standard) = alphabet(&args)?;
    Ok(Box::new(Encode {
        alphabet,
        zero_group: standard,
        include_delimiter: args.flag("include_delimiter"),
    }))
}

fn build_decode(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(DECODE_ARGS, args)?;
    let (alphabet, _) = alphabet(&args)?;
    // A character of the alphabet is a digit, never the zero group (so the
    // default `z` simply has no effect with Z85 or the RFC 1924 set).
    let zero_group = args
        .bytes("zero_group")
        .first()
        .copied()
        .filter(|z| !alphabet.contains(z));
    Ok(Box::new(Decode {
        digit: reverse_table(&alphabet),
        remove_non_alphabet: args.flag("remove_non_alphabet"),
        zero_group,
    }))
}
