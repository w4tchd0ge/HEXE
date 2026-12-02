//! `a1z26-encode` and `a1z26-decode`: letters as their place in the
//! alphabet, a = 1 … z = 26.
//!
//! A classical pen-and-paper code, written here from its definition and
//! CyberChef's description of its options. Encoding keeps only the ASCII
//! letters (either case) and writes their numbers between delimiters;
//! decoding writes lower-case letters.

use serde_json::Value;

use super::{invalid, typed, CHECK_EVERY};
use crate::ops::{
    ArgKind, ArgSpec, ArgsError, ByteFormat, Capped, OpCx, OpError, OpGroup, OpSpec, Operation,
};

/// The longest delimiter, in bytes.
const MAX_DELIMITER: usize = 64;

const ARGS: &[ArgSpec] = &[ArgSpec {
    key: "delimiter",
    label: "Delimiter",
    help: "Between the numbers; CyberChef offers space, comma, ;, :, \\n, \\r\\n",
    secret: false,
    required: false,
    random_len: None,
    kind: ArgKind::Bytes {
        max: MAX_DELIMITER,
        formats: &[ByteFormat::Escaped, ByteFormat::Hex],
        default_format: ByteFormat::Escaped,
        default: " ",
    },
}];

/// Registry entry for encoding.
pub(super) const ENCODE: OpSpec = OpSpec {
    id: "a1z26-encode",
    title: "A1Z26 encode",
    group: OpGroup::Crypto,
    help: "Write each letter as its number, a = 1 … z = 26",
    description: "Writes each ASCII letter of the input, either case, as its place in the \
        alphabet (a = 1 … z = 26), with the delimiter between the numbers. Everything else, \
        digits, spaces, punctuation, the bytes of non-ASCII characters and invalid UTF-8 \
        included, is dropped.",
    names: &["A1Z26 Cipher Encode"],
    keywords: &["a1z26", "alphabet position", "letter numbers", "classical"],
    args: ARGS,
    build: build_encode,
    summary: None,
};

/// Registry entry for decoding.
pub(super) const DECODE: OpSpec = OpSpec {
    id: "a1z26-decode",
    title: "A1Z26 decode",
    group: OpGroup::Crypto,
    help: "Read numbers 1 to 26 as the letters a to z",
    description: "Splits the input on the delimiter and reads each piece as a whole number \
        from 1 to 26 (spaces and line breaks around it allowed, leading zeros too), writing the \
        lower-case letter at that place in the alphabet. A piece that is not such a number \
        fails with its position; CyberChef reads JavaScript number syntax there (`0x1a`, \
        `2.5`), which is refused here. An empty input gives an empty output.",
    names: &["A1Z26 Cipher Decode"],
    keywords: &["a1z26", "alphabet position", "letter numbers", "classical"],
    args: ARGS,
    build: build_decode,
    summary: None,
};

/// A built `a1z26-encode` or `a1z26-decode`.
#[derive(Debug, Clone)]
struct A1z26 {
    delimiter: Vec<u8>,
    decode: bool,
}

fn build_encode(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    build(args, false)
}

fn build_decode(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    build(args, true)
}

fn build(args: &Value, decode: bool) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(ARGS, args)?;
    let delimiter = args.bytes("delimiter");
    if delimiter.is_empty() {
        return Err(invalid(
            "delimiter",
            "give a delimiter: without one the numbers run together",
        ));
    }
    Ok(Box::new(A1z26 {
        delimiter: delimiter.to_vec(),
        decode,
    }))
}

/// The number a piece of decoder input stands for: ASCII whitespace around
/// it, an optional `+` and decimal digits; `None` for anything else.
fn number(piece: &[u8]) -> Option<u64> {
    let piece = piece.trim_ascii();
    let digits = piece.strip_prefix(b"+").unwrap_or(piece);
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    Some(digits.iter().fold(0u64, |n, d| {
        n.saturating_mul(10).saturating_add(u64::from(d - b'0'))
    }))
}

impl A1z26 {
    fn encode(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let mut out = Capped::new(cx.limit, input.len().saturating_mul(3));
        let mut first = true;
        for chunk in input.chunks(CHECK_EVERY) {
            cx.check()?;
            for b in chunk.iter().filter(|b| b.is_ascii_alphabetic()) {
                if !first {
                    out.push(&self.delimiter)?;
                }
                first = false;
                let n = b.to_ascii_lowercase() - b'a' + 1;
                if n >= 10 {
                    out.push(&[b'0' + n / 10, b'0' + n % 10])?;
                } else {
                    out.push_byte(b'0' + n)?;
                }
            }
        }
        Ok(out.into_inner())
    }

    fn decode(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        if input.is_empty() {
            return Ok(Vec::new());
        }
        let mut out = Capped::new(cx.limit, input.len() / 2 + 1);
        let mut at = 0;
        let mut since_check = 0;
        loop {
            let rest = input.get(at..).unwrap_or_default();
            let end = find(rest, &self.delimiter).unwrap_or(rest.len());
            let piece = rest.get(..end).unwrap_or_default();
            match number(piece) {
                Some(n @ 1..=26) => out.push_byte(b'a' + u8::try_from(n - 1).unwrap_or(0))?,
                _ => {
                    return Err(OpError::Invalid {
                        offset: at,
                        message: "all numbers must be between 1 and 26; this piece is not one"
                            .to_owned(),
                    })
                }
            }
            since_check += end + self.delimiter.len();
            if since_check >= CHECK_EVERY {
                cx.check()?;
                since_check = 0;
            }
            if end == rest.len() {
                return Ok(out.into_inner());
            }
            at += end + self.delimiter.len();
        }
    }
}

/// The first place `needle` (not empty) occurs in `hay`.
fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.len() == 1 {
        let b = needle.first()?;
        return hay.iter().position(|h| h == b);
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

impl Operation for A1z26 {
    fn id(&self) -> &str {
        if self.decode {
            DECODE.id
        } else {
            ENCODE.id
        }
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        if self.decode {
            self.decode(input, cx)
        } else {
            self.encode(input, cx)
        }
    }
}
