//! The `hexe:check:v1:` share string (spec §7 sharing scheme): a check's TOML
//! bytes, gzip-compressed then base64-encoded behind a typed prefix. The same
//! `gzip → base64 → typed-prefix` shape the recipe share string
//! (`hexe:transmutation:v1:`) uses, defined here so a check library is
//! shareable as one copy-pasteable token.
//!
//! Decoding caps the inflated size so a crafted token cannot expand without
//! bound (zip-bomb safe); the decoded bytes are then handed to the ordinary
//! [`Check::from_toml`](super::Check::from_toml) loader, which applies its own
//! parse limits and validation.

use std::io::{Read, Write};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;

/// The typed prefix of a shared check.
pub const PREFIX: &str = "hexe:check:v1:";

/// Largest decoded (inflated) check a share string may expand to.
const MAX_DECODED: usize = 1 << 20;

/// Why a share string could not be decoded.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[non_exhaustive]
pub enum ShareError {
    /// The string did not start with [`PREFIX`].
    #[error("not a `{PREFIX}…` check share string")]
    BadPrefix,
    /// The base64 payload did not decode.
    #[error("invalid base64 in share string")]
    Base64,
    /// The gzip stream was malformed or truncated.
    #[error("invalid gzip stream in share string")]
    Gzip,
    /// The inflated check exceeded [`MAX_DECODED`].
    #[error("shared check is too large once decoded (over {MAX_DECODED} bytes)")]
    TooLarge,
}

/// Encodes a check's TOML bytes into a `hexe:check:v1:` share string.
pub fn encode(toml_bytes: &[u8]) -> String {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::best());
    // Writing to an in-memory buffer cannot fail; fall back to raw on the
    // impossible error rather than panicking.
    let compressed = if encoder.write_all(toml_bytes).is_ok() {
        encoder.finish().unwrap_or_default()
    } else {
        Vec::new()
    };
    format!("{PREFIX}{}", STANDARD.encode(compressed))
}

/// Decodes a `hexe:check:v1:` share string back to the check's TOML bytes,
/// enforcing the inflated-size cap. Never panics.
pub fn decode(share: &str) -> Result<Vec<u8>, ShareError> {
    let b64 = share.strip_prefix(PREFIX).ok_or(ShareError::BadPrefix)?;
    let compressed = STANDARD
        .decode(b64.trim())
        .map_err(|_| ShareError::Base64)?;
    let mut decoder = GzDecoder::new(compressed.as_slice());
    // Read one byte past the cap to detect overflow.
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        match decoder.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if out.len() + n > MAX_DECODED {
                    return Err(ShareError::TooLarge);
                }
                out.extend_from_slice(&buf[..n]);
            }
            Err(_) => return Err(ShareError::Gzip),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        let toml = b"[check]\nid = \"x\"\nkind = \"single\"\n";
        let share = encode(toml);
        assert!(share.starts_with(PREFIX));
        assert_eq!(decode(&share).unwrap(), toml);
    }

    #[test]
    fn rejects_bad_prefix_and_base64() {
        assert_eq!(decode("nope:abc"), Err(ShareError::BadPrefix));
        assert_eq!(
            decode(&format!("{PREFIX}not*base64*")),
            Err(ShareError::Base64)
        );
    }

    #[test]
    fn rejects_non_gzip_payload() {
        let share = format!("{PREFIX}{}", STANDARD.encode(b"plain, not gzip"));
        assert_eq!(decode(&share), Err(ShareError::Gzip));
    }

    #[test]
    fn caps_the_inflated_size() {
        // A highly compressible 4 MiB input inflates past the 1 MiB cap.
        let big = vec![b'a'; 4 * (1 << 20)];
        let share = encode(&big);
        assert_eq!(decode(&share), Err(ShareError::TooLarge));
    }
}
