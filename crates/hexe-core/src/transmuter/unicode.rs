//! `\uXXXX` Unicode escaping (JavaScript/JSON style, UTF-16 surrogate pairs
//! above the BMP) and unescaping (also accepts `\u{1F600}`).
//!
//! Invalid UTF-8 input bytes pass through untouched in both directions.

use std::fmt::Write as _;

use super::hex::hex_val;
use super::UnicodeEscapeMode;

/// Escapes characters selected by `mode` as `\uXXXX` (lowercase hex).
pub(super) fn encode(input: &[u8], mode: UnicodeEscapeMode) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut buf = String::new();
    for chunk in input.utf8_chunks() {
        for c in chunk.valid().chars() {
            let escape = match mode {
                UnicodeEscapeMode::AllChars => true,
                UnicodeEscapeMode::NonAscii => !c.is_ascii() || c == '\\',
            };
            if escape {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    buf.clear();
                    // Writing to a String cannot fail.
                    let _ = write!(buf, "\\u{unit:04x}");
                    out.extend_from_slice(buf.as_bytes());
                }
            } else {
                let mut tmp = [0u8; 4];
                out.extend_from_slice(c.encode_utf8(&mut tmp).as_bytes());
            }
        }
        out.extend_from_slice(chunk.invalid());
    }
    out
}

/// Reads exactly four hex digits as a UTF-16 code unit.
fn read_u16(digits: &[u8]) -> Option<u16> {
    if digits.len() != 4 {
        return None;
    }
    digits
        .iter()
        .try_fold(0u16, |acc, &d| Some(acc << 4 | u16::from(hex_val(d)?)))
}

/// Parses an escape at the start of `rest` (which begins with `\u`); returns
/// the character and bytes consumed.
fn parse_escape(rest: &[u8]) -> Option<(char, usize)> {
    if rest.get(2) == Some(&b'{') {
        let digits = rest
            .get(3..)?
            .iter()
            .take(7)
            .take_while(|&&b| hex_val(b).is_some())
            .count();
        if digits == 0 || digits > 6 || rest.get(3 + digits) != Some(&b'}') {
            return None;
        }
        let cp = rest
            .get(3..3 + digits)?
            .iter()
            .try_fold(0u32, |acc, &d| Some(acc << 4 | u32::from(hex_val(d)?)))?;
        return char::from_u32(cp).map(|c| (c, 4 + digits));
    }
    let unit = read_u16(rest.get(2..6)?)?;
    match unit {
        0xd800..=0xdbff => {
            if rest.get(6..8) != Some(b"\\u".as_slice()) {
                return None;
            }
            let low = read_u16(rest.get(8..12)?)?;
            if !(0xdc00..=0xdfff).contains(&low) {
                return None;
            }
            let cp = 0x10000 + ((u32::from(unit) - 0xd800) << 10) + (u32::from(low) - 0xdc00);
            char::from_u32(cp).map(|c| (c, 12))
        }
        // Lone low surrogate: leave the text as-is.
        0xdc00..=0xdfff => None,
        _ => char::from_u32(u32::from(unit)).map(|c| (c, 6)),
    }
}

/// Decodes `\uXXXX`, surrogate pairs and `\u{X..}`. Malformed escapes and
/// lone surrogates pass through unchanged.
pub(super) fn decode(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    while let Some(&b) = input.get(i) {
        if b == b'\\' && input.get(i + 1) == Some(&b'u') {
            if let Some((c, len)) = input.get(i..).and_then(parse_escape) {
                let mut tmp = [0u8; 4];
                out.extend_from_slice(c.encode_utf8(&mut tmp).as_bytes());
                i += len;
                continue;
            }
        }
        out.push(b);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn dec(s: &str) -> String {
        String::from_utf8(decode(s.as_bytes())).unwrap()
    }

    #[test]
    fn encode_vectors() {
        assert_eq!(
            encode("aé😀\\".as_bytes(), UnicodeEscapeMode::NonAscii),
            br"a\u00e9\ud83d\ude00\u005c".to_vec()
        );
        assert_eq!(
            encode(b"<a", UnicodeEscapeMode::AllChars),
            br"\u003c\u0061".to_vec()
        );
        assert_eq!(
            encode(b"\xff", UnicodeEscapeMode::AllChars),
            b"\xff".to_vec()
        );
    }

    #[test]
    fn decode_vectors() {
        assert_eq!(dec(r"\u003cscript\u003E"), "<script>");
        assert_eq!(dec(r"\uD83D\uDE00"), "😀");
        assert_eq!(dec(r"\u{1F600}\u{41}"), "😀A");
    }

    #[test]
    fn malformed_pass_through() {
        assert_eq!(dec(r"\u12"), r"\u12");
        assert_eq!(dec(r"\uzzzz"), r"\uzzzz");
        assert_eq!(dec(r"\ud83d"), r"\ud83d");
        assert_eq!(dec(r"\ud83dx"), r"\ud83dx");
        assert_eq!(dec(r"\ude00"), r"\ude00");
        assert_eq!(dec(r"\ud83d\u0041"), r"\ud83dA");
        assert_eq!(dec(r"\u{110000}"), r"\u{110000}");
        assert_eq!(dec(r"\u{}"), r"\u{}");
        assert_eq!(dec(r"\x41\n"), r"\x41\n");
        assert_eq!(dec("\\"), "\\");
    }

    proptest! {
        #[test]
        fn round_trip_both_modes(data in proptest::collection::vec(any::<u8>(), 0..256)) {
            for mode in [UnicodeEscapeMode::NonAscii, UnicodeEscapeMode::AllChars] {
                prop_assert_eq!(decode(&encode(&data, mode)), data.clone());
            }
        }

        #[test]
        fn round_trip_strings(s in "\\PC*") {
            prop_assert_eq!(decode(&encode(s.as_bytes(), UnicodeEscapeMode::NonAscii)), s.as_bytes().to_vec());
        }

        #[test]
        fn decode_never_panics(data in proptest::collection::vec(any::<u8>(), 0..256)) {
            let _ = decode(&data);
        }
    }
}
