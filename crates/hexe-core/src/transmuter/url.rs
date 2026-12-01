//! URL percent-encoding and (lenient or strict) percent-decoding.

use super::hex::hex_val;
use super::{DecodeError, UrlEncodeMode};

const HEX_UPPER: &[u8; 16] = b"0123456789ABCDEF";

/// RFC 3986 unreserved characters.
fn is_unreserved(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~')
}

/// Bytes escaped by [`UrlEncodeMode::KeyChars`]: space, controls, non-ASCII
/// and characters with syntactic meaning in URLs, queries or HTML attributes.
fn is_key_char(b: u8) -> bool {
    !(0x21..0x7f).contains(&b)
        || matches!(
            b,
            b'%' | b'&'
                | b'+'
                | b'='
                | b'?'
                | b'#'
                | b'/'
                | b':'
                | b';'
                | b','
                | b'@'
                | b'$'
                | b'"'
                | b'<'
                | b'>'
                | b'\''
                | b'`'
                | b'{'
                | b'}'
                | b'|'
                | b'\\'
                | b'^'
                | b'['
                | b']'
        )
}

/// Appends `%XX` (uppercase hex) for `b`.
fn push_pct(out: &mut Vec<u8>, b: u8) {
    out.push(b'%');
    // Both nibbles are < 16, so indexing the 16-entry table cannot panic.
    out.push(HEX_UPPER[usize::from(b >> 4)]);
    out.push(HEX_UPPER[usize::from(b & 0x0f)]);
}

/// Percent-encodes the bytes selected by `mode`.
pub(super) fn encode(input: &[u8], mode: UrlEncodeMode) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    for &b in input {
        let escape = match mode {
            UrlEncodeMode::KeyChars => is_key_char(b),
            UrlEncodeMode::NonUnreserved => !is_unreserved(b),
            UrlEncodeMode::AllChars => true,
        };
        if escape {
            push_pct(&mut out, b);
        } else {
            out.push(b);
        }
    }
    out
}

/// Percent-decodes. Malformed escapes pass through unless `strict`; in `form`
/// mode `+` becomes a space.
pub(super) fn decode(input: &[u8], strict: bool, form: bool) -> Result<Vec<u8>, DecodeError> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    while let Some(&b) = input.get(i) {
        match b {
            b'%' => {
                let hi = input.get(i + 1).and_then(|&c| hex_val(c));
                let lo = input.get(i + 2).and_then(|&c| hex_val(c));
                match (hi, lo) {
                    (Some(hi), Some(lo)) => {
                        out.push(hi << 4 | lo);
                        i += 3;
                    }
                    _ if strict => return Err(DecodeError::InvalidPercentEscape { offset: i }),
                    _ => {
                        out.push(b'%');
                        i += 1;
                    }
                }
            }
            b'+' if form => {
                out.push(b' ');
                i += 1;
            }
            _ => {
                out.push(b);
                i += 1;
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn key_chars_mode() {
        assert_eq!(
            encode(b"a b&c=d/e?f#g", UrlEncodeMode::KeyChars),
            b"a%20b%26c%3Dd%2Fe%3Ff%23g"
        );
        assert_eq!(
            encode(b"<script>alert(1)</script>", UrlEncodeMode::KeyChars),
            b"%3Cscript%3Ealert(1)%3C%2Fscript%3E"
        );
        assert_eq!(encode(b"\xff\x00\n", UrlEncodeMode::KeyChars), b"%FF%00%0A");
        assert_eq!(
            encode(b"A-z_0.9~!*()", UrlEncodeMode::KeyChars),
            b"A-z_0.9~!*()"
        );
    }

    #[test]
    fn non_unreserved_mode() {
        assert_eq!(
            encode(b"A-z_0.9~!*()", UrlEncodeMode::NonUnreserved),
            b"A-z_0.9~%21%2A%28%29"
        );
        assert_eq!(
            encode("é".as_bytes(), UrlEncodeMode::NonUnreserved),
            b"%C3%A9"
        );
    }

    #[test]
    fn all_chars_mode() {
        assert_eq!(encode(b"ab", UrlEncodeMode::AllChars), b"%61%62");
    }

    #[test]
    fn decode_basic_and_mixed_case() {
        assert_eq!(decode(b"a%20b%2fc%2F", false, false).unwrap(), b"a b/c/");
        assert_eq!(decode(b"%C3%A9", false, false).unwrap(), "é".as_bytes());
    }

    #[test]
    fn lenient_passes_invalid_escapes_through() {
        assert_eq!(decode(b"100%", false, false).unwrap(), b"100%");
        assert_eq!(decode(b"%zz%4", false, false).unwrap(), b"%zz%4");
        assert_eq!(decode(b"%%41", false, false).unwrap(), b"%A");
    }

    #[test]
    fn strict_rejects_invalid_escapes() {
        assert_eq!(
            decode(b"ab%4", true, false),
            Err(DecodeError::InvalidPercentEscape { offset: 2 })
        );
        assert_eq!(
            decode(b"%g0", true, false),
            Err(DecodeError::InvalidPercentEscape { offset: 0 })
        );
        assert_eq!(decode(b"%41", true, false).unwrap(), b"A");
    }

    #[test]
    fn plus_only_decodes_in_form_mode() {
        assert_eq!(decode(b"a+b%2B", false, false).unwrap(), b"a+b+");
        assert_eq!(decode(b"a+b%2B", false, true).unwrap(), b"a b+");
    }

    proptest! {
        #[test]
        fn round_trip_all_modes(data in proptest::collection::vec(any::<u8>(), 0..256)) {
            for mode in [UrlEncodeMode::KeyChars, UrlEncodeMode::NonUnreserved, UrlEncodeMode::AllChars] {
                let enc = encode(&data, mode);
                prop_assert_eq!(decode(&enc, true, false).unwrap(), data.clone());
                prop_assert_eq!(decode(&enc, false, true).unwrap(), data.clone());
            }
        }

        #[test]
        fn decode_never_panics(data in proptest::collection::vec(any::<u8>(), 0..256)) {
            let _ = decode(&data, true, true);
            let lenient = decode(&data, false, false);
            prop_assert!(lenient.is_ok());
        }
    }
}
