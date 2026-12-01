//! Base32 (RFC 4648 §6, standard alphabet `A–Z2–7`) encoding with `=`
//! padding and decoding that accepts either case and optional padding.
//!
//! Hand-rolled: five input bytes map to eight output characters. Decoding
//! ignores ASCII whitespace (like base64 decode) and tolerates non-canonical
//! trailing bits; it rejects characters outside the alphabet, `=` anywhere
//! but a trailing run, padding that does not complete an 8-character group,
//! and lengths no byte count can produce (1, 3 or 6 characters in the last
//! group).

use super::DecodeError;

/// The RFC 4648 §6 alphabet.
const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// Encodes `input`, padding the last group to eight characters with `=`.
pub(super) fn encode(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len().div_ceil(5).saturating_mul(8));
    for chunk in input.chunks(5) {
        let mut block = [0u8; 5];
        for (dst, src) in block.iter_mut().zip(chunk) {
            *dst = *src;
        }
        let bits = block.iter().fold(0u64, |acc, &b| (acc << 8) | u64::from(b));
        // Characters carrying data: ceil(bits / 5) for 1..=5 bytes.
        let used = (chunk.len() * 8).div_ceil(5);
        for i in 0..8 {
            if i < used {
                let idx = ((bits >> (35 - 5 * i)) & 0x1f) as usize;
                // `idx` is masked to 0..32, the alphabet's length.
                out.push(ALPHABET.get(idx).copied().unwrap_or(b'='));
            } else {
                out.push(b'=');
            }
        }
    }
    out
}

/// The 5-bit value of an alphabet character (either case).
fn value(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a'),
        b'2'..=b'7' => Some(b - b'2' + 26),
        _ => None,
    }
}

/// Decodes base32 (either case, padding optional, whitespace ignored).
pub(super) fn decode(input: &[u8]) -> Result<Vec<u8>, DecodeError> {
    let mut chars: Vec<(usize, u8)> = Vec::with_capacity(input.len());
    for (offset, &b) in input.iter().enumerate() {
        if !b.is_ascii_whitespace() {
            chars.push((offset, b));
        }
    }
    let data_len = chars
        .iter()
        .rposition(|&(_, b)| b != b'=')
        .map_or(0, |p| p + 1);
    let padding = chars.len() - data_len;
    let (data, _) = chars.split_at(data_len);
    // Characters first, so a typo is reported as such rather than as a
    // length problem.
    let mut values = Vec::with_capacity(data_len);
    for &(offset, b) in data {
        values.push(value(b).ok_or_else(|| {
            DecodeError::InvalidBase32(if b == b'=' {
                format!("padding at byte {offset} before the end")
            } else {
                format!("invalid character {b:#04x} at byte {offset}")
            })
        })?);
    }
    if padding > 0 && !chars.len().is_multiple_of(8) {
        return Err(DecodeError::InvalidBase32(format!(
            "padding leaves {} characters, not a multiple of 8",
            chars.len()
        )));
    }
    // Bytes carried by a final group of 0..=7 characters (1, 3, 6 impossible).
    let tail_bytes = match data_len % 8 {
        0 => 0,
        2 => 1,
        4 => 2,
        5 => 3,
        7 => 4,
        n => {
            return Err(DecodeError::InvalidBase32(format!(
                "a final group of {n} characters encodes no whole byte count"
            )))
        }
    };
    if padding > 0 && (data_len % 8 == 0 || padding != 8 - data_len % 8) {
        return Err(DecodeError::InvalidBase32(format!(
            "{padding} padding characters after a final group of {}",
            data_len % 8
        )));
    }
    let mut out = Vec::with_capacity((data_len / 8) * 5 + tail_bytes);
    for group in values.chunks(8) {
        let mut bits = group.iter().fold(0u64, |acc, &v| (acc << 5) | u64::from(v));
        bits <<= 5 * (8 - group.len());
        let bytes = if group.len() == 8 { 5 } else { tail_bytes };
        for i in 0..bytes {
            out.push((bits >> (32 - 8 * i)) as u8);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// RFC 4648 §10 test vectors.
    const RFC4648: &[(&str, &str)] = &[
        ("", ""),
        ("f", "MY======"),
        ("fo", "MZXQ===="),
        ("foo", "MZXW6==="),
        ("foob", "MZXW6YQ="),
        ("fooba", "MZXW6YTB"),
        ("foobar", "MZXW6YTBOI======"),
    ];

    #[test]
    fn rfc4648_vectors() {
        for (plain, enc) in RFC4648 {
            assert_eq!(encode(plain.as_bytes()), enc.as_bytes(), "{plain}");
            assert_eq!(decode(enc.as_bytes()).unwrap(), plain.as_bytes());
            let lower = enc.to_ascii_lowercase();
            assert_eq!(decode(lower.as_bytes()).unwrap(), plain.as_bytes());
            let unpadded = enc.trim_end_matches('=');
            assert_eq!(decode(unpadded.as_bytes()).unwrap(), plain.as_bytes());
            assert_eq!(
                decode(unpadded.to_ascii_lowercase().as_bytes()).unwrap(),
                plain.as_bytes()
            );
        }
    }

    #[test]
    fn tolerates_whitespace_mixed_case_and_trailing_bits() {
        assert_eq!(decode(b"MZXW6\r\nYTBOI======").unwrap(), b"foobar");
        assert_eq!(decode(b"  mZxW6yTb ").unwrap(), b"fooba");
        // Non-canonical trailing bits (`MZ` instead of `MY`) are accepted.
        assert_eq!(decode(b"MZ======").unwrap(), b"f");
        assert_eq!(decode(b"MZ").unwrap(), b"f");
    }

    #[test]
    fn rejects_garbage() {
        let bad: &[&[u8]] = &[
            b"MZXW6!==",         // invalid character
            b"MZXW1===",         // `1` is not in the alphabet
            b"MY==MY==",         // padding in the middle
            b"MY=",              // padding not completing a group
            b"MY=======",        // too much padding
            b"MZXW6YQ==",        // nine characters with padding
            b"M",                // impossible length 1
            b"MZX",              // impossible length 3
            b"MZXW6Y",           // impossible length 6
            b"M=======",         // impossible length 1, padded
            b"========",         // padding only
            b"MZXW6YTBM",        // impossible length 9
            b"MY======MY======", // padding before the last group
            b"\xff\xfe\x00z",    // non-ASCII
        ];
        for b in bad {
            assert!(
                matches!(decode(b), Err(DecodeError::InvalidBase32(_))),
                "{:?} -> {:?}",
                String::from_utf8_lossy(b),
                decode(b)
            );
        }
        assert_eq!(
            decode(b"MZXW6!==").unwrap_err().to_string(),
            "invalid base32: invalid character 0x21 at byte 5"
        );
    }

    #[test]
    fn empty_and_whitespace_only() {
        assert_eq!(encode(b""), b"");
        assert_eq!(decode(b"").unwrap(), b"");
        assert_eq!(decode(b" \n\t").unwrap(), b"");
    }

    proptest! {
        #[test]
        fn round_trip(data in proptest::collection::vec(any::<u8>(), 0..256)) {
            let enc = encode(&data);
            prop_assert_eq!(enc.len(), data.len().div_ceil(5) * 8);
            prop_assert_eq!(decode(&enc).unwrap(), data.clone());
            let lower = enc.to_ascii_lowercase();
            prop_assert_eq!(decode(&lower).unwrap(), data.clone());
            let unpadded: Vec<u8> = enc.iter().copied().filter(|&b| b != b'=').collect();
            prop_assert_eq!(decode(&unpadded).unwrap(), data);
        }

        #[test]
        fn decode_never_panics(data in proptest::collection::vec(any::<u8>(), 0..256)) {
            let _ = decode(&data);
        }

        #[test]
        fn decode_never_panics_on_alphabet_soup(s in "[A-Za-z2-7=01 \n]{0,64}") {
            let _ = decode(s.as_bytes());
        }
    }
}
