//! Gzip / deflate decompression with an output-size cap.

use std::io::Read;

use flate2::read::{DeflateDecoder, MultiGzDecoder, ZlibDecoder};

use super::{DecodeError, MAX_DECOMPRESSED_LEN};

/// Reads `reader` to the end, failing if output exceeds the cap.
fn read_capped<R: Read>(reader: R, limit: u64) -> Result<Vec<u8>, DecodeError> {
    let mut out = Vec::new();
    reader
        .take(limit.saturating_add(1))
        .read_to_end(&mut out)
        .map_err(|e| DecodeError::Decompress(e.to_string()))?;
    if u64::try_from(out.len()).unwrap_or(u64::MAX) > limit {
        return Err(DecodeError::OutputTooLarge { limit });
    }
    Ok(out)
}

/// Decompresses gzip (all concatenated members).
pub(super) fn gunzip(input: &[u8]) -> Result<Vec<u8>, DecodeError> {
    gunzip_within(input, MAX_DECOMPRESSED_LEN)
}

/// [`gunzip`] that never inflates past `limit` bytes (itself capped at
/// [`MAX_DECOMPRESSED_LEN`]).
pub(super) fn gunzip_within(input: &[u8], limit: u64) -> Result<Vec<u8>, DecodeError> {
    if input.is_empty() {
        return Err(DecodeError::Decompress("empty input".into()));
    }
    read_capped(MultiGzDecoder::new(input), limit.min(MAX_DECOMPRESSED_LEN))
}

/// Decompresses HTTP "deflate": zlib-wrapped first, then raw deflate (servers
/// disagree on which one the content-coding means).
pub(super) fn inflate(input: &[u8]) -> Result<Vec<u8>, DecodeError> {
    inflate_within(input, MAX_DECOMPRESSED_LEN)
}

/// [`inflate`] that never inflates past `limit` bytes (itself capped at
/// [`MAX_DECOMPRESSED_LEN`]).
pub(super) fn inflate_within(input: &[u8], limit: u64) -> Result<Vec<u8>, DecodeError> {
    if input.is_empty() {
        return Err(DecodeError::Decompress("empty input".into()));
    }
    let limit = limit.min(MAX_DECOMPRESSED_LEN);
    match read_capped(ZlibDecoder::new(input), limit) {
        Ok(out) => Ok(out),
        Err(e @ DecodeError::OutputTooLarge { .. }) => Err(e),
        Err(_) => read_capped(DeflateDecoder::new(input), limit),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::{DeflateEncoder, GzEncoder, ZlibEncoder};
    use flate2::Compression;
    use proptest::prelude::*;
    use std::io::Write;

    fn gz(data: &[u8]) -> Vec<u8> {
        let mut e = GzEncoder::new(Vec::new(), Compression::default());
        e.write_all(data).unwrap();
        e.finish().unwrap()
    }

    #[test]
    fn gzip_round_trip() {
        assert_eq!(gunzip(&gz(b"hello gzip")).unwrap(), b"hello gzip");
        let mut two = gz(b"ab");
        two.extend(gz(b"cd"));
        assert_eq!(gunzip(&two).unwrap(), b"abcd");
    }

    #[test]
    fn deflate_zlib_and_raw() {
        let mut z = ZlibEncoder::new(Vec::new(), Compression::default());
        z.write_all(b"zlib body").unwrap();
        assert_eq!(inflate(&z.finish().unwrap()).unwrap(), b"zlib body");
        let mut d = DeflateEncoder::new(Vec::new(), Compression::default());
        d.write_all(b"raw body").unwrap();
        assert_eq!(inflate(&d.finish().unwrap()).unwrap(), b"raw body");
    }

    #[test]
    fn corrupt_input_is_an_error() {
        assert!(gunzip(b"not gzip").is_err());
        assert!(gunzip(b"").is_err());
        assert!(inflate(b"").is_err());
        let mut truncated = gz(b"hello hello hello");
        truncated.truncate(truncated.len() / 2);
        assert!(gunzip(&truncated).is_err());
    }

    #[test]
    fn bomb_is_capped() {
        let bomb = gz(&[0u8; 4096]);
        assert!(bomb.len() < 100);
        assert_eq!(
            read_capped(MultiGzDecoder::new(bomb.as_slice()), 4095),
            Err(DecodeError::OutputTooLarge { limit: 4095 })
        );
        assert_eq!(
            read_capped(MultiGzDecoder::new(bomb.as_slice()), 4096).map(|v| v.len()),
            Ok(4096)
        );
    }

    proptest! {
        #[test]
        fn never_panics(data in proptest::collection::vec(any::<u8>(), 0..256)) {
            let _ = gunzip(&data);
            let _ = inflate(&data);
        }
    }
}
