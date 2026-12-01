//! Hex encoding and tolerant hex decoding.

use super::DecodeError;

const HEX_LOWER: &[u8; 16] = b"0123456789abcdef";

/// Value of an ASCII hex digit.
pub(super) fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Lowercase hex string of `input` as bytes, no separators.
pub(super) fn encode(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len() * 2);
    for &b in input {
        // Both nibbles are < 16, so indexing the 16-entry table cannot panic.
        out.push(HEX_LOWER[usize::from(b >> 4)]);
        out.push(HEX_LOWER[usize::from(b & 0x0f)]);
    }
    out
}

/// Separators skipped anywhere in hex input.
fn is_separator(b: u8) -> bool {
    b.is_ascii_whitespace() || matches!(b, b':' | b',' | b'-')
}

/// Decodes hex, skipping whitespace, `:`, `,`, `-` and `0x`/`\x` prefixes
/// (prefixes are recognised only at byte boundaries).
pub(super) fn decode(input: &[u8]) -> Result<Vec<u8>, DecodeError> {
    let mut out = Vec::with_capacity(input.len() / 2);
    let mut pending: Option<u8> = None;
    let mut i = 0;
    while let Some(&b) = input.get(i) {
        if is_separator(b) {
            i += 1;
            continue;
        }
        if pending.is_none()
            && matches!(b, b'0' | b'\\')
            && matches!(input.get(i + 1), Some(b'x' | b'X'))
        {
            i += 2;
            continue;
        }
        let nibble = hex_val(b).ok_or(DecodeError::InvalidHexDigit { offset: i, byte: b })?;
        match pending.take() {
            Some(hi) => out.push(hi << 4 | nibble),
            None => pending = Some(nibble),
        }
        i += 1;
    }
    if pending.is_some() {
        return Err(DecodeError::OddHexDigits);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn known_vectors() {
        assert_eq!(encode(b""), b"");
        assert_eq!(encode(b"foobar"), b"666f6f626172");
        assert_eq!(encode(&[0x00, 0xff, 0x10]), b"00ff10");
        assert_eq!(decode(b"666F6f626172").unwrap(), b"foobar");
    }

    #[test]
    fn tolerates_separators_and_prefixes() {
        assert_eq!(decode(b"de:ad:be:ef").unwrap(), [0xde, 0xad, 0xbe, 0xef]);
        assert_eq!(
            decode(b"0xde 0xAD\n0Xbe,0xef").unwrap(),
            [0xde, 0xad, 0xbe, 0xef]
        );
        assert_eq!(decode(b"0xdead0xbeef").unwrap(), [0xde, 0xad, 0xbe, 0xef]);
        assert_eq!(decode(b"\\x41\\x42").unwrap(), b"AB");
        assert_eq!(decode(b"  41 42\t43  ").unwrap(), b"ABC");
        assert_eq!(decode(b"0x00").unwrap(), [0x00]);
        // A "0x" that straddles a byte ("a" + "0x") is not a prefix.
        assert_eq!(
            decode(b"a0x1"),
            Err(DecodeError::InvalidHexDigit {
                offset: 2,
                byte: b'x'
            })
        );
    }

    #[test]
    fn errors() {
        assert_eq!(decode(b"abc"), Err(DecodeError::OddHexDigits));
        assert_eq!(
            decode(b"4g"),
            Err(DecodeError::InvalidHexDigit {
                offset: 1,
                byte: b'g'
            })
        );
    }

    proptest! {
        #[test]
        fn round_trip(data in proptest::collection::vec(any::<u8>(), 0..256)) {
            prop_assert_eq!(decode(&encode(&data)).unwrap(), data);
        }

        #[test]
        fn decode_never_panics(data in proptest::collection::vec(any::<u8>(), 0..256)) {
            let _ = decode(&data);
        }
    }
}
