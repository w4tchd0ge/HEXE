//! `charcode-encode`, `charcode-decode`: text ↔ the numbers of its Unicode
//! code points, in any base from 2 to 36.

use serde_json::Value;

use crate::ops::{ArgSpec, ArgsError, OpCx, OpError, OpGroup, OpSpec, Operation};

use super::common::{
    bad_arg, delimiter, impl_operation, int, invalid, pieces, trimmed, typed, utf8, Out,
};

const BASE: ArgSpec = int("base", "Base", "Number base, 2 to 36", (2, 36, 16));

const ENCODE_ARGS: &[ArgSpec] = &[
    delimiter("delimiter", "Delimiter", "Written between two numbers", " "),
    BASE,
];

const DECODE_ARGS: &[ArgSpec] = &[
    delimiter("delimiter", "Delimiter", "What separates two numbers", " "),
    BASE,
];

/// Registry entry for encoding.
pub(super) const ENCODE: OpSpec = OpSpec {
    id: "charcode-encode",
    help: "Write each character as its code point",
    description: "Writes the Unicode code point of every character of the UTF-8 input as a number in the chosen base, separated by the delimiter. In base 16 a number is padded to 2, 4, 6 or 8 digits. Input that is not UTF-8 fails with the offset of the first invalid byte.",
    title: "Charcode encode",
    group: OpGroup::Encoding,
    names: &["To Charcode"],
    keywords: &["codepoint", "ordinal", "ord", "unicode"],
    args: ENCODE_ARGS,
    build: build_encode,
    summary: None,
};

/// Registry entry for decoding.
pub(super) const DECODE: OpSpec = OpSpec {
    id: "charcode-decode",
    help: "Read code points back into text",
    description: "Reads numbers in the chosen base, separated by the delimiter, as Unicode code points and writes the characters as UTF-8 (always, also for code points below 256). Empty pieces are skipped; a piece that is not a number of that base or not a code point fails with its offset. In base 16, one undelimited run longer than 17 characters is read two digits at a time.",
    title: "Charcode decode",
    group: OpGroup::Encoding,
    names: &["From Charcode"],
    keywords: &["codepoint", "ordinal", "chr", "unicode"],
    args: DECODE_ARGS,
    build: build_decode,
    summary: None,
};

/// `charcode-encode`, built.
#[derive(Debug, Clone)]
struct Encode {
    delimiter: Vec<u8>,
    base: u32,
}

/// Appends `value` in `base` (2–36, lower-case digits), left-padded with
/// zeros to `width`.
pub(super) fn push_radix(
    out: &mut Out<'_, '_>,
    mut value: u32,
    base: u32,
    width: usize,
) -> Result<(), OpError> {
    // 32 binary digits is the longest a u32 gets.
    let mut digits = [b'0'; 32];
    let mut n = 0;
    let base = base.clamp(2, 36);
    loop {
        let d = char::from_digit(value % base, base).unwrap_or('0');
        if let Some(slot) = digits.get_mut(n) {
            // A radix digit is ASCII.
            *slot = u8::try_from(d).unwrap_or(b'0');
        }
        n += 1;
        value /= base;
        if value == 0 {
            break;
        }
    }
    for _ in n..width {
        out.byte(b'0')?;
    }
    for d in digits.get(..n).unwrap_or_default().iter().rev() {
        out.byte(*d)?;
    }
    Ok(())
}

impl Encode {
    fn go(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let text = utf8(input)?;
        let mut out = Out::new(cx, input.len().saturating_mul(3));
        for (i, c) in text.chars().enumerate() {
            if i > 0 {
                out.push(&self.delimiter)?;
            }
            let cp = u32::from(c);
            let width = match (self.base, cp) {
                (16, 0..=0xFF) => 2,
                (16, 0x100..=0xFFFF) => 4,
                (16, _) => 6,
                _ => 0,
            };
            push_radix(&mut out, cp, self.base, width)?;
        }
        Ok(out.finish())
    }
}

impl_operation!(Encode, ENCODE);

/// `charcode-decode`, built.
#[derive(Debug, Clone)]
struct Decode {
    delimiter: Vec<u8>,
    base: u32,
}

impl Decode {
    fn piece(&self, out: &mut Out<'_, '_>, offset: usize, piece: &[u8]) -> Result<(), OpError> {
        let (lead, digits) = trimmed(piece);
        if digits.is_empty() {
            return out.work(piece.len().max(1));
        }
        let at = offset + lead;
        let bad = || invalid(at, format!("not a base-{} number", self.base));
        let text = std::str::from_utf8(digits).map_err(|_| bad())?;
        if !text.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(bad());
        }
        let cp = u32::from_str_radix(text, self.base).map_err(|_| bad())?;
        let c = char::from_u32(cp).ok_or_else(|| invalid(at, "not a Unicode code point"))?;
        let mut buf = [0u8; 4];
        out.push(c.encode_utf8(&mut buf).as_bytes())
    }

    fn go(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let mut out = Out::new(cx, input.len() / 2);
        let undelimited = self.base == 16 && super::common::find(input, &self.delimiter).is_none();
        if undelimited && input.len() > 17 {
            // One long hex run: two digits per character (in another base a
            // single number can be this long).
            for (n, pair) in input.chunks(2).enumerate() {
                self.piece(&mut out, n * 2, pair)?;
            }
        } else {
            for (offset, piece) in pieces(input, &self.delimiter) {
                self.piece(&mut out, offset, piece)?;
            }
        }
        Ok(out.finish())
    }
}

impl_operation!(Decode, DECODE);

/// The base argument (its spec keeps it within 2–36).
fn base(args: &crate::ops::Args) -> u32 {
    u32::try_from(args.int("base")).unwrap_or(16).clamp(2, 36)
}

fn build_encode(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(ENCODE_ARGS, args)?;
    Ok(Box::new(Encode {
        delimiter: args.bytes("delimiter").to_vec(),
        base: base(&args),
    }))
}

fn build_decode(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(DECODE_ARGS, args)?;
    let delimiter = args.bytes("delimiter").to_vec();
    if delimiter.is_empty() {
        return Err(bad_arg("delimiter", "the delimiter is empty"));
    }
    Ok(Box::new(Decode {
        delimiter,
        base: base(&args),
    }))
}
