//! Base64 (RFC 4648 standard and URL-safe alphabets) encoding and lenient
//! decoding.

use base64::alphabet;
use base64::engine::general_purpose::{
    GeneralPurpose, GeneralPurposeConfig, STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD,
};
use base64::engine::DecodePaddingMode;
use base64::Engine as _;

use super::{Base64Variant, DecodeError};

/// Decoding engine used after normalising input to the standard alphabet with
/// padding stripped; tolerates non-zero trailing bits.
const LENIENT: GeneralPurpose = GeneralPurpose::new(
    &alphabet::STANDARD,
    GeneralPurposeConfig::new()
        .with_decode_padding_mode(DecodePaddingMode::RequireNone)
        .with_decode_allow_trailing_bits(true),
);

/// Encodes `input` with the chosen alphabet and padding.
pub(super) fn encode(input: &[u8], variant: Base64Variant) -> Vec<u8> {
    let s = match variant {
        Base64Variant::Standard => STANDARD.encode(input),
        Base64Variant::StandardNoPad => STANDARD_NO_PAD.encode(input),
        Base64Variant::UrlSafe => URL_SAFE.encode(input),
        Base64Variant::UrlSafeNoPad => URL_SAFE_NO_PAD.encode(input),
    };
    s.into_bytes()
}

/// Decodes base64 in either alphabet (or a mix), ignoring ASCII whitespace
/// and accepting missing or partial trailing padding.
pub(super) fn decode(input: &[u8]) -> Result<Vec<u8>, DecodeError> {
    let mut cleaned: Vec<u8> = input
        .iter()
        .filter(|b| !b.is_ascii_whitespace())
        .map(|&b| match b {
            b'-' => b'+',
            b'_' => b'/',
            other => other,
        })
        .collect();
    while cleaned.last() == Some(&b'=') {
        cleaned.pop();
    }
    LENIENT
        .decode(&cleaned)
        .map_err(|e| DecodeError::InvalidBase64(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// RFC 4648 §10 test vectors.
    const RFC4648: &[(&str, &str)] = &[
        ("", ""),
        ("f", "Zg=="),
        ("fo", "Zm8="),
        ("foo", "Zm9v"),
        ("foob", "Zm9vYg=="),
        ("fooba", "Zm9vYmE="),
        ("foobar", "Zm9vYmFy"),
    ];

    #[test]
    fn rfc4648_vectors() {
        for (plain, enc) in RFC4648 {
            assert_eq!(
                encode(plain.as_bytes(), Base64Variant::Standard),
                enc.as_bytes()
            );
            assert_eq!(decode(enc.as_bytes()).unwrap(), plain.as_bytes());
            let unpadded = enc.trim_end_matches('=');
            assert_eq!(
                encode(plain.as_bytes(), Base64Variant::StandardNoPad),
                unpadded.as_bytes()
            );
            assert_eq!(decode(unpadded.as_bytes()).unwrap(), plain.as_bytes());
        }
    }

    #[test]
    fn url_safe_alphabet() {
        let data = [0xfb, 0xff, 0xbf];
        assert_eq!(encode(&data, Base64Variant::Standard), b"+/+/");
        assert_eq!(encode(&data, Base64Variant::UrlSafe), b"-_-_");
        assert_eq!(encode(&[0xfb], Base64Variant::UrlSafe), b"-w==");
        assert_eq!(encode(&[0xfb], Base64Variant::UrlSafeNoPad), b"-w");
        assert_eq!(decode(b"-_-_").unwrap(), data);
        assert_eq!(decode(b"+/-_").unwrap(), data);
    }

    #[test]
    fn tolerates_whitespace_and_padding() {
        assert_eq!(decode(b"Zm9v\r\nYmFy").unwrap(), b"foobar");
        assert_eq!(decode(b"  Zm 9v Yg  ").unwrap(), b"foob");
        assert_eq!(decode(b"Zm9vYg=").unwrap(), b"foob");
        // Non-canonical trailing bits are accepted.
        assert_eq!(decode(b"Zh==").unwrap(), b"f");
    }

    #[test]
    fn rejects_garbage() {
        assert!(matches!(
            decode(b"Zm9v!"),
            Err(DecodeError::InvalidBase64(_))
        ));
        assert!(matches!(decode(b"Z"), Err(DecodeError::InvalidBase64(_))));
        assert!(matches!(
            decode(b"Zg==Zg=="),
            Err(DecodeError::InvalidBase64(_))
        ));
    }

    proptest! {
        #[test]
        fn round_trip_all_variants(data in proptest::collection::vec(any::<u8>(), 0..256)) {
            for v in [
                Base64Variant::Standard,
                Base64Variant::StandardNoPad,
                Base64Variant::UrlSafe,
                Base64Variant::UrlSafeNoPad,
            ] {
                prop_assert_eq!(decode(&encode(&data, v)).unwrap(), data.clone());
            }
        }

        #[test]
        fn decode_never_panics(data in proptest::collection::vec(any::<u8>(), 0..256)) {
            let _ = decode(&data);
        }
    }
}
