//! `octal-encode`, `octal-decode`: bytes ↔ their values as octal numbers.

use serde_json::Value;

use crate::ops::{ArgSpec, ArgsError, OpCx, OpError, OpGroup, OpSpec, Operation};

use super::charcode::push_radix;
use super::common::{bad_arg, delimiter, impl_operation, invalid, pieces, trimmed, typed, Out};

const ENCODE_ARGS: &[ArgSpec] = &[delimiter(
    "delimiter",
    "Delimiter",
    "Written between two numbers",
    " ",
)];

const DECODE_ARGS: &[ArgSpec] = &[delimiter(
    "delimiter",
    "Delimiter",
    "What separates two numbers",
    " ",
)];

/// Registry entry for encoding.
pub(super) const ENCODE: OpSpec = OpSpec {
    id: "octal-encode",
    help: "Write each byte as an octal number",
    description: "Writes the value of every byte as an octal number without padding (0 to 377), separated by the delimiter. Any bytes are accepted, UTF-8 or not.",
    title: "Octal encode",
    group: OpGroup::Encoding,
    names: &["To Octal"],
    keywords: &["base8", "oct"],
    args: ENCODE_ARGS,
    build: build_encode,
    summary: None,
};

/// Registry entry for decoding.
pub(super) const DECODE: OpSpec = OpSpec {
    id: "octal-decode",
    help: "Read octal numbers back into bytes",
    description: "Reads octal numbers separated by the delimiter as byte values. Empty pieces are skipped; a piece that is not an octal number, or one over 377, fails with its offset.",
    title: "Octal decode",
    group: OpGroup::Encoding,
    names: &["From Octal"],
    keywords: &["base8", "oct"],
    args: DECODE_ARGS,
    build: build_decode,
    summary: None,
};

/// `octal-encode`, built.
#[derive(Debug, Clone)]
struct Encode {
    delimiter: Vec<u8>,
}

impl Encode {
    fn go(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let mut out = Out::new(cx, input.len().saturating_mul(4));
        for (i, &b) in input.iter().enumerate() {
            if i > 0 {
                out.push(&self.delimiter)?;
            }
            push_radix(&mut out, u32::from(b), 8, 0)?;
        }
        Ok(out.finish())
    }
}

impl_operation!(Encode, ENCODE);

/// `octal-decode`, built.
#[derive(Debug, Clone)]
struct Decode {
    delimiter: Vec<u8>,
}

impl Decode {
    fn go(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let mut out = Out::new(cx, input.len() / 2);
        for (offset, piece) in pieces(input, &self.delimiter) {
            let (lead, digits) = trimmed(piece);
            if digits.is_empty() {
                out.work(piece.len().max(1))?;
                continue;
            }
            let at = offset + lead;
            if !digits.iter().all(|b| (b'0'..=b'7').contains(b)) {
                return Err(invalid(at, "not an octal number"));
            }
            let significant = digits
                .iter()
                .position(|&b| b != b'0')
                .and_then(|p| digits.get(p..))
                .unwrap_or_default();
            if significant.len() > 3 {
                return Err(invalid(at, "over 377"));
            }
            let value = significant
                .iter()
                .fold(0u32, |acc, d| acc * 8 + u32::from(d - b'0'));
            out.byte(u8::try_from(value).map_err(|_| invalid(at, "over 377"))?)?;
        }
        Ok(out.finish())
    }
}

impl_operation!(Decode, DECODE);

fn build_encode(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(ENCODE_ARGS, args)?;
    Ok(Box::new(Encode {
        delimiter: args.bytes("delimiter").to_vec(),
    }))
}

fn build_decode(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(DECODE_ARGS, args)?;
    let delimiter = args.bytes("delimiter").to_vec();
    if delimiter.is_empty() {
        return Err(bad_arg("delimiter", "the delimiter is empty"));
    }
    Ok(Box::new(Decode { delimiter }))
}
