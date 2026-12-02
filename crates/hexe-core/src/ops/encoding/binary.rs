//! `binary-encode`, `binary-decode`: bytes ↔ groups of `0` / `1` digits.

use serde_json::Value;

use crate::ops::{ArgSpec, ArgsError, OpCx, OpError, OpGroup, OpSpec, Operation};

use super::common::{delimiter, impl_operation, int, invalid, typed, usize_arg, Out};

const ENCODE_ARGS: &[ArgSpec] = &[
    delimiter(
        "delimiter",
        "Delimiter",
        "Written between two bytes; may be empty",
        " ",
    ),
    int(
        "byte_length",
        "Byte length",
        "Digits per byte: shorter values are padded with zeros on the left",
        (1, 256, 8),
    ),
];

const DECODE_ARGS: &[ArgSpec] = &[
    delimiter(
        "delimiter",
        "Delimiter",
        "Removed before reading; may be empty",
        " ",
    ),
    int(
        "byte_length",
        "Byte length",
        "Digits per byte; of a longer group the low eight bits are kept",
        (1, 256, 8),
    ),
];

/// Registry entry for encoding.
pub(super) const ENCODE: OpSpec = OpSpec {
    id: "binary-encode",
    help: "Write each byte as binary digits",
    description: "Writes every byte as binary digits, most significant first, padded on the left to the byte length (8 by default) and separated by the delimiter. Any bytes are accepted, UTF-8 or not.",
    title: "Binary encode",
    group: OpGroup::Encoding,
    names: &["To Binary"],
    keywords: &["bits", "base2", "bin"],
    args: ENCODE_ARGS,
    build: build_encode,
    summary: None,
};

/// Registry entry for decoding.
pub(super) const DECODE: OpSpec = OpSpec {
    id: "binary-decode",
    help: "Read binary digits back into bytes",
    description: "Removes the delimiter and ASCII whitespace, then reads the 0 / 1 digits one byte length at a time (a shorter last group is read as it is). Any other byte fails with its offset.",
    title: "Binary decode",
    group: OpGroup::Encoding,
    names: &["From Binary"],
    keywords: &["bits", "base2", "bin"],
    args: DECODE_ARGS,
    build: build_decode,
    summary: None,
};

/// `binary-encode`, built.
#[derive(Debug, Clone)]
struct Encode {
    delimiter: Vec<u8>,
    byte_length: usize,
}

impl Encode {
    fn go(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let mut out = Out::new(cx, input.len().saturating_mul(9));
        for (i, &b) in input.iter().enumerate() {
            if i > 0 {
                out.push(&self.delimiter)?;
            }
            // The digits of `b` without leading zeros (one digit for 0).
            let significant = (8 - b.leading_zeros() as usize).max(1);
            for _ in significant..self.byte_length {
                out.byte(b'0')?;
            }
            for bit in (0..significant).rev() {
                out.byte(if b >> bit & 1 == 1 { b'1' } else { b'0' })?;
            }
        }
        Ok(out.finish())
    }
}

impl_operation!(Encode, ENCODE);

/// `binary-decode`, built.
#[derive(Debug, Clone)]
struct Decode {
    delimiter: Vec<u8>,
    byte_length: usize,
}

impl Decode {
    fn go(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let mut out = Out::new(cx, input.len() / 8 + 1);
        let (mut value, mut digits) = (0u8, 0usize);
        let mut i = 0;
        while let Some(&b) = input.get(i) {
            let rest = input.get(i..).unwrap_or_default();
            if !self.delimiter.is_empty() && rest.starts_with(&self.delimiter) {
                i += self.delimiter.len();
                out.work(self.delimiter.len())?;
                continue;
            }
            i += 1;
            match b {
                b'0' | b'1' => {
                    // Shifting out the high bits keeps the low eight.
                    value = value << 1 | (b - b'0');
                    digits += 1;
                    if digits == self.byte_length {
                        out.byte(value)?;
                        (value, digits) = (0, 0);
                    } else {
                        out.work(1)?;
                    }
                }
                _ if b.is_ascii_whitespace() => out.work(1)?,
                _ => return Err(invalid(i - 1, "not a binary digit")),
            }
        }
        if digits > 0 {
            out.byte(value)?;
        }
        Ok(out.finish())
    }
}

impl_operation!(Decode, DECODE);

fn build_encode(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(ENCODE_ARGS, args)?;
    Ok(Box::new(Encode {
        delimiter: args.bytes("delimiter").to_vec(),
        byte_length: usize_arg(&args, "byte_length").max(1),
    }))
}

fn build_decode(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(DECODE_ARGS, args)?;
    Ok(Box::new(Decode {
        delimiter: args.bytes("delimiter").to_vec(),
        byte_length: usize_arg(&args, "byte_length").max(1),
    }))
}
