//! `decimal-encode`, `decimal-decode`: bytes ↔ their values as decimal
//! numbers.

use serde_json::Value;

use crate::ops::{ArgSpec, ArgsError, OpCx, OpError, OpGroup, OpSpec, Operation};

use super::common::{bad_arg, delimiter, flag, impl_operation, invalid, pieces, typed, Out};

const ENCODE_ARGS: &[ArgSpec] = &[
    delimiter("delimiter", "Delimiter", "Written between two numbers", " "),
    flag(
        "signed",
        "Signed values",
        "Write bytes from 128 up as negative numbers (255 is -1)",
        false,
    ),
];

const DECODE_ARGS: &[ArgSpec] = &[
    delimiter("delimiter", "Delimiter", "What separates two numbers", " "),
    flag(
        "auto",
        "Auto delimiter",
        "Split on anything that is not a digit or a minus sign instead",
        false,
    ),
    flag(
        "signed",
        "Signed values",
        "Accept negative numbers; they wrap to a byte (-1 is 255)",
        false,
    ),
];

/// Registry entry for encoding.
pub(super) const ENCODE: OpSpec = OpSpec {
    id: "decimal-encode",
    help: "Write each byte as a decimal number",
    description: "Writes the value of every byte as a decimal number (0 to 255, or -128 to 127 with signed values), separated by the delimiter. Any bytes are accepted, UTF-8 or not.",
    title: "Decimal encode",
    group: OpGroup::Encoding,
    names: &["To Decimal"],
    keywords: &["ordinal", "integer", "bytes", "base10"],
    args: ENCODE_ARGS,
    build: build_encode,
    summary: None,
};

/// Registry entry for decoding.
pub(super) const DECODE: OpSpec = OpSpec {
    id: "decimal-decode",
    help: "Read decimal numbers back into bytes",
    description: "Reads decimal numbers separated by the delimiter (or, with the auto delimiter, by anything that is not a digit or a minus sign) as byte values. Empty pieces are skipped. A piece that is not a number, or a number outside 0 to 255, fails with its offset; with signed values any whole number is accepted and wraps to a byte.",
    title: "Decimal decode",
    group: OpGroup::Encoding,
    names: &["From Decimal"],
    keywords: &["ordinal", "integer", "bytes", "base10"],
    args: DECODE_ARGS,
    build: build_decode,
    summary: None,
};

/// `decimal-encode`, built.
#[derive(Debug, Clone)]
struct Encode {
    delimiter: Vec<u8>,
    signed: bool,
}

impl Encode {
    fn go(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let mut out = Out::new(cx, input.len().saturating_mul(4));
        for (i, &b) in input.iter().enumerate() {
            if i > 0 {
                out.push(&self.delimiter)?;
            }
            let text = if self.signed {
                i8::from_ne_bytes([b]).to_string()
            } else {
                b.to_string()
            };
            out.push(text.as_bytes())?;
        }
        Ok(out.finish())
    }
}

impl_operation!(Encode, ENCODE);

/// `decimal-decode`, built.
#[derive(Debug, Clone)]
struct Decode {
    /// `None` is the auto delimiter.
    delimiter: Option<Vec<u8>>,
    signed: bool,
}

impl Decode {
    fn piece(&self, out: &mut Out<'_, '_>, offset: usize, piece: &[u8]) -> Result<(), OpError> {
        let (lead, digits) = super::common::trimmed(piece);
        if digits.is_empty() {
            return out.work(piece.len().max(1));
        }
        let at = offset + lead;
        let bad = || invalid(at, "not a decimal number");
        let (negative, magnitude) = match digits.split_first() {
            Some((b'-', rest)) => (true, rest),
            _ => (false, digits),
        };
        if magnitude.is_empty() || !magnitude.iter().all(u8::is_ascii_digit) {
            return Err(bad());
        }
        if negative && !self.signed {
            return Err(invalid(at, "a negative number needs signed values"));
        }
        let byte = if self.signed {
            // Any whole number wraps to a byte: only its value modulo 256
            // matters, which the digits give without overflow.
            let low = magnitude
                .iter()
                .fold(0u32, |acc, d| (acc * 10 + u32::from(d - b'0')) % 256);
            let low = u8::try_from(low).unwrap_or(0);
            if negative {
                low.wrapping_neg()
            } else {
                low
            }
        } else {
            std::str::from_utf8(magnitude)
                .ok()
                .and_then(|t| t.trim_start_matches('0').parse::<u8>().ok())
                .or_else(|| magnitude.iter().all(|&d| d == b'0').then_some(0))
                .ok_or_else(|| invalid(at, "over 255"))?
        };
        out.byte(byte)
    }

    fn go(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let mut out = Out::new(cx, input.len() / 2);
        match &self.delimiter {
            Some(delimiter) => {
                for (offset, piece) in pieces(input, delimiter) {
                    self.piece(&mut out, offset, piece)?;
                }
            }
            None => {
                let mut start = 0;
                let is_part = |b: &u8| b.is_ascii_digit() || *b == b'-';
                while start < input.len() {
                    let rest = input.get(start..).unwrap_or_default();
                    let skip = rest.iter().take_while(|b| !is_part(b)).count();
                    let len = rest
                        .get(skip..)
                        .unwrap_or_default()
                        .iter()
                        .take_while(|b| is_part(b))
                        .count();
                    out.work(skip)?;
                    if len > 0 {
                        let piece = rest.get(skip..skip + len).unwrap_or_default();
                        self.piece(&mut out, start + skip, piece)?;
                    }
                    start += skip + len;
                }
            }
        }
        Ok(out.finish())
    }
}

impl_operation!(Decode, DECODE);

fn build_encode(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(ENCODE_ARGS, args)?;
    Ok(Box::new(Encode {
        delimiter: args.bytes("delimiter").to_vec(),
        signed: args.flag("signed"),
    }))
}

fn build_decode(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(DECODE_ARGS, args)?;
    let delimiter = if args.flag("auto") {
        None
    } else {
        let delimiter = args.bytes("delimiter").to_vec();
        if delimiter.is_empty() {
            return Err(bad_arg("delimiter", "the delimiter is empty"));
        }
        Some(delimiter)
    };
    Ok(Box::new(Decode {
        delimiter,
        signed: args.flag("signed"),
    }))
}
