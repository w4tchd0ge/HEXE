//! `punycode-encode`, `punycode-decode`: RFC 3492 Punycode, written here
//! from the RFC (the `idna` crate was not taken). Without the domain-name
//! option the whole input is one string; with it each label of a domain name
//! is handled on its own and carries the `xn--` prefix.
//!
//! Both directions are quadratic in the worst case (one pass over the
//! string per distinct code point, one insertion per decoded character), so
//! the input is capped at [`MAX_INPUT`] and the declared cost grows with the
//! square of its length.

use serde_json::Value;

use crate::ops::{ArgSpec, ArgsError, Cost, OpCx, OpError, OpGroup, OpSpec, Operation};

use super::common::{flag, impl_operation, invalid, typed, utf8, Out};

/// Largest input either direction accepts.
pub(super) const MAX_INPUT: usize = 16 * 1024;

// RFC 3492 §5: the parameter values for Punycode.
const BASE: u32 = 36;
const TMIN: u32 = 1;
const TMAX: u32 = 26;
const SKEW: u32 = 38;
const DAMP: u32 = 700;
const INITIAL_BIAS: u32 = 72;
const INITIAL_N: u32 = 128;
const DELIMITER: u8 = b'-';
/// The ACE prefix of an internationalised label.
const ACE_PREFIX: &str = "xn--";

const ENCODE_ARGS: &[ArgSpec] = &[flag(
    "idn",
    "Internationalised domain name",
    "Encode each non-ASCII label of a domain name on its own, with the xn-- prefix",
    false,
)];

const DECODE_ARGS: &[ArgSpec] = &[flag(
    "idn",
    "Internationalised domain name",
    "Decode each label that starts with xn-- and leave the others",
    false,
)];

/// Registry entry for encoding.
pub(super) const ENCODE: OpSpec = OpSpec {
    id: "punycode-encode",
    help: "Encode Unicode text as Punycode",
    description: "RFC 3492 Punycode of the UTF-8 input, taken as one string. With the domain-name option every whitespace-separated word is read as a name ([local@]label.label…): labels with non-ASCII characters are encoded and prefixed with xn--, the others and the part before an @ are kept; no case folding or other IDNA mapping is done. Input that is not UTF-8 fails with the offset of the first invalid byte. The input may be at most 16 KiB.",
    title: "Punycode encode",
    group: OpGroup::Encoding,
    names: &["To Punycode"],
    keywords: &["idn", "idna", "xn--", "domain", "rfc3492"],
    args: ENCODE_ARGS,
    build: build_encode,
    summary: None,
};

/// Registry entry for decoding.
pub(super) const DECODE: OpSpec = OpSpec {
    id: "punycode-decode",
    help: "Decode Punycode to Unicode text",
    description: "Decodes RFC 3492 Punycode to UTF-8, the whole input as one string. With the domain-name option every label that starts with xn-- is decoded and the rest is kept. A byte that is not ASCII (so any non-UTF-8 byte), a character that is not a Punycode digit or a number that overflows fails with its offset. The input may be at most 16 KiB.",
    title: "Punycode decode",
    group: OpGroup::Encoding,
    names: &["From Punycode"],
    keywords: &["idn", "idna", "xn--", "domain", "rfc3492"],
    args: DECODE_ARGS,
    build: build_decode,
    summary: None,
};

/// RFC 3492 §6.1: bias adaptation.
fn adapt(delta: u32, points: u32, first: bool) -> u32 {
    let mut delta = if first { delta / DAMP } else { delta / 2 };
    delta += delta / points.max(1);
    let mut k = 0;
    while delta > ((BASE - TMIN) * TMAX) / 2 {
        delta /= BASE - TMIN;
        k += BASE;
    }
    k + (BASE - TMIN + 1) * delta / (delta + SKEW)
}

/// The threshold for position `k` under `bias` (RFC 3492 §6.2).
fn threshold(k: u32, bias: u32) -> u32 {
    if k <= bias {
        TMIN
    } else if k >= bias + TMAX {
        TMAX
    } else {
        k - bias
    }
}

/// The character of digit `d` (0–35): `a`–`z`, then `0`–`9`.
fn digit_char(d: u32) -> u8 {
    // `d` is below 36 wherever this is called.
    let d = u8::try_from(d % BASE).unwrap_or(0);
    if d < 26 {
        b'a' + d
    } else {
        b'0' + (d - 26)
    }
}

/// The digit a character stands for, either case.
fn digit_value(b: u8) -> Option<u32> {
    match b {
        b'a'..=b'z' => Some(u32::from(b - b'a')),
        b'A'..=b'Z' => Some(u32::from(b - b'A')),
        b'0'..=b'9' => Some(u32::from(b - b'0') + 26),
        _ => None,
    }
}

fn overflow(offset: usize) -> OpError {
    invalid(offset, "Punycode overflow")
}

/// RFC 3492 §6.3: encodes `text` onto `out`. `offset` is where `text`
/// starts in the input, for errors.
fn encode(text: &str, offset: usize, out: &mut Out<'_, '_>) -> Result<(), OpError> {
    let chars: Vec<u32> = text.chars().map(u32::from).collect();
    let total = u32::try_from(chars.len()).map_err(|_| overflow(offset))?;
    let mut basic = 0u32;
    for &c in &chars {
        if c < INITIAL_N {
            // A basic code point is ASCII.
            out.byte(u8::try_from(c).unwrap_or(b'?'))?;
            basic += 1;
        }
    }
    if basic > 0 {
        out.byte(DELIMITER)?;
    }
    let (mut n, mut delta, mut bias, mut handled) = (INITIAL_N, 0u32, INITIAL_BIAS, basic);
    while handled < total {
        // The smallest code point not handled yet.
        let Some(next) = chars.iter().copied().filter(|&c| c >= n).min() else {
            break;
        };
        delta = (next - n)
            .checked_mul(handled + 1)
            .and_then(|d| delta.checked_add(d))
            .ok_or_else(|| overflow(offset))?;
        n = next;
        for &c in &chars {
            if c < n {
                delta = delta.checked_add(1).ok_or_else(|| overflow(offset))?;
            }
            if c == n {
                let mut q = delta;
                let mut k = BASE;
                loop {
                    let t = threshold(k, bias);
                    if q < t {
                        break;
                    }
                    out.byte(digit_char(t + (q - t) % (BASE - t)))?;
                    q = (q - t) / (BASE - t);
                    k += BASE;
                }
                out.byte(digit_char(q))?;
                bias = adapt(delta, handled + 1, handled == basic);
                delta = 0;
                handled += 1;
            }
        }
        out.work(chars.len())?;
        delta = delta.checked_add(1).ok_or_else(|| overflow(offset))?;
        n = n.checked_add(1).ok_or_else(|| overflow(offset))?;
    }
    Ok(())
}

/// RFC 3492 §6.2: decodes `text` onto `out`. `offset` is where `text`
/// starts in the input, for errors.
fn decode(text: &[u8], offset: usize, out: &mut Out<'_, '_>) -> Result<(), OpError> {
    if let Some(bad) = text.iter().position(|b| !b.is_ascii()) {
        return Err(invalid(offset + bad, "not an ASCII character"));
    }
    // Everything before the last delimiter is literal.
    let (literal, mut pos) = match text.iter().rposition(|&b| b == DELIMITER) {
        Some(at) => (text.get(..at).unwrap_or_default(), at + 1),
        None => (&[][..], 0),
    };
    let mut chars: Vec<char> = literal.iter().map(|&b| char::from(b)).collect();
    let (mut n, mut i, mut bias) = (INITIAL_N, 0u32, INITIAL_BIAS);
    while pos < text.len() {
        let start = pos;
        let old_i = i;
        let mut w = 1u32;
        let mut k = BASE;
        loop {
            let digit = text
                .get(pos)
                .ok_or_else(|| invalid(offset + start, "unfinished Punycode number"))
                .and_then(|&b| {
                    digit_value(b).ok_or_else(|| invalid(offset + pos, "not a Punycode digit"))
                })?;
            pos += 1;
            i = digit
                .checked_mul(w)
                .and_then(|d| i.checked_add(d))
                .ok_or_else(|| overflow(offset + start))?;
            let t = threshold(k, bias);
            if digit < t {
                break;
            }
            w = w
                .checked_mul(BASE - t)
                .ok_or_else(|| overflow(offset + start))?;
            k += BASE;
        }
        let points = u32::try_from(chars.len() + 1).map_err(|_| overflow(offset + start))?;
        bias = adapt(i - old_i, points, old_i == 0);
        n = n
            .checked_add(i / points)
            .ok_or_else(|| overflow(offset + start))?;
        i %= points;
        let c =
            char::from_u32(n).ok_or_else(|| invalid(offset + start, "not a Unicode code point"))?;
        // `i` is at most the length, by the modulo above.
        let at = (i as usize).min(chars.len());
        chars.insert(at, c);
        out.work(chars.len() - at + 8)?;
        i += 1;
    }
    let mut buf = [0u8; 4];
    for c in chars {
        out.push(c.encode_utf8(&mut buf).as_bytes())?;
    }
    Ok(())
}

/// Whether `c` separates the labels of a domain name (RFC 3490 §3.1).
fn is_dot(c: char) -> bool {
    matches!(c, '.' | '\u{3002}' | '\u{FF0E}' | '\u{FF61}')
}

/// Quadratic cost: one unit per 256 character steps.
fn quadratic(input_len: usize) -> Cost {
    let n = u64::try_from(input_len).unwrap_or(u64::MAX);
    Cost {
        work: (n.saturating_mul(n) / 256).saturating_add(Cost::linear(input_len).work),
        memory: 0,
    }
}

fn too_long() -> OpError {
    OpError::Refused("Punycode input is over 16 KiB".to_owned())
}

/// `punycode-encode`, built.
#[derive(Debug, Clone, Copy)]
struct Encode {
    idn: bool,
}

/// One label of a domain name: encoded with the ACE prefix when it has a
/// non-ASCII character, kept otherwise.
fn encode_label(label: &str, offset: usize, out: &mut Out<'_, '_>) -> Result<(), OpError> {
    if label.is_ascii() {
        return out.push(label.as_bytes());
    }
    out.push(ACE_PREFIX.as_bytes())?;
    encode(label, offset, out)
}

/// One whitespace-free word read as `[local@]label.label…`.
fn encode_name(word: &str, offset: usize, out: &mut Out<'_, '_>) -> Result<(), OpError> {
    let split = word.find('@').map_or(0, |at| at + 1);
    out.push(word.get(..split).unwrap_or_default().as_bytes())?;
    let domain = word.get(split..).unwrap_or_default();
    let mut label_start = 0;
    for (at, c) in domain.char_indices() {
        if is_dot(c) {
            let label = domain.get(label_start..at).unwrap_or_default();
            encode_label(label, offset + split + label_start, out)?;
            out.byte(b'.')?;
            label_start = at + c.len_utf8();
        }
    }
    let label = domain.get(label_start..).unwrap_or_default();
    encode_label(label, offset + split + label_start, out)
}

impl Encode {
    fn go(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        cx.check()?;
        if input.len() > MAX_INPUT {
            return Err(too_long());
        }
        let text = utf8(input)?;
        let mut out = Out::new(cx, input.len() + 8);
        if !self.idn {
            encode(text, 0, &mut out)?;
            return Ok(out.finish());
        }
        // Word by word, the whitespace between kept as it is.
        let mut pos = 0;
        while pos < text.len() {
            let rest = text.get(pos..).unwrap_or_default();
            let gap = rest
                .find(|c: char| !c.is_ascii_whitespace())
                .unwrap_or(rest.len());
            out.push(rest.get(..gap).unwrap_or_default().as_bytes())?;
            let rest = rest.get(gap..).unwrap_or_default();
            let len = rest
                .find(|c: char| c.is_ascii_whitespace())
                .unwrap_or(rest.len());
            encode_name(rest.get(..len).unwrap_or_default(), pos + gap, &mut out)?;
            pos += gap + len;
        }
        Ok(out.finish())
    }

    fn cost_of(&self, input_len: usize) -> Cost {
        quadratic(input_len)
    }
}

impl_operation!(Encode, ENCODE, cost);

/// `punycode-decode`, built.
#[derive(Debug, Clone, Copy)]
struct Decode {
    idn: bool,
}

impl Decode {
    fn go(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        cx.check()?;
        if input.len() > MAX_INPUT {
            return Err(too_long());
        }
        let mut out = Out::new(cx, input.len());
        if !self.idn {
            decode(input, 0, &mut out)?;
            return Ok(out.finish());
        }
        // Labels end at a dot, an `@` or ASCII whitespace; the separators
        // and every label without the prefix are kept as they are.
        let mut start = 0;
        let is_separator = |b: u8| b == b'.' || b == b'@' || b.is_ascii_whitespace();
        while start <= input.len() {
            let rest = input.get(start..).unwrap_or_default();
            let len = rest
                .iter()
                .position(|&b| is_separator(b))
                .unwrap_or(rest.len());
            let label = rest.get(..len).unwrap_or_default();
            let prefixed = label
                .get(..ACE_PREFIX.len())
                .is_some_and(|p| p.eq_ignore_ascii_case(ACE_PREFIX.as_bytes()));
            if prefixed {
                let body = label.get(ACE_PREFIX.len()..).unwrap_or_default();
                decode(body, start + ACE_PREFIX.len(), &mut out)?;
            } else {
                out.push(label)?;
            }
            match rest.get(len) {
                Some(&separator) => out.byte(separator)?,
                None => break,
            }
            start += len + 1;
        }
        Ok(out.finish())
    }

    fn cost_of(&self, input_len: usize) -> Cost {
        quadratic(input_len)
    }
}

impl_operation!(Decode, DECODE, cost);

fn build_encode(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(ENCODE_ARGS, args)?;
    Ok(Box::new(Encode {
        idn: args.flag("idn"),
    }))
}

fn build_decode(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(DECODE_ARGS, args)?;
    Ok(Box::new(Decode {
        idn: args.flag("idn"),
    }))
}
