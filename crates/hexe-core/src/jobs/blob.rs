//! Stored output blobs: zstd (pure-Rust `ruzstd` encoder, fastest level)
//! with a raw fallback, and the line transcript format.
//!
//! `ruzstd`'s encoder is young, so packing is defensive: a panic inside it
//! or a frame that does not decode back to the input stores the bytes raw
//! (codec `raw`) instead. Unpacking treats the database as untrusted: the
//! decoded size is capped and a bad frame is an error, never a panic.

use std::io::Read as _;
use std::panic::{catch_unwind, AssertUnwindSafe};

use super::model::{OutputLine, Stream};

/// Codec name of zstd blobs.
pub const ZSTD: &str = "zstd";
/// Codec name of uncompressed blobs.
pub const RAW: &str = "raw";

/// Compresses `bytes`; returns the blob and its codec.
pub fn pack(bytes: &[u8]) -> (Vec<u8>, &'static str) {
    if bytes.is_empty() {
        return (Vec::new(), RAW);
    }
    let packed = catch_unwind(AssertUnwindSafe(|| {
        ruzstd::encoding::compress_to_vec(bytes, ruzstd::encoding::CompressionLevel::Fastest)
    }));
    match packed {
        Ok(z) if z.len() < bytes.len() && frame_is_exactly(&z, bytes) => (z, ZSTD),
        Ok(_) => (bytes.to_vec(), RAW),
        Err(_) => {
            tracing::warn!(
                len = bytes.len(),
                "zstd encoder panicked; storing output raw"
            );
            (bytes.to_vec(), RAW)
        }
    }
}

/// True when the zstd `frame` decodes to exactly `bytes`: not a prefix of
/// them and not more. The decoder is asked for one byte more than the
/// input, so a frame that goes on after it is told apart.
pub(crate) fn frame_is_exactly(frame: &[u8], bytes: &[u8]) -> bool {
    unpack(frame, ZSTD, bytes.len().saturating_add(1))
        .ok()
        .as_deref()
        == Some(bytes)
}

/// Decodes a blob stored by [`pack`]; at most `cap` bytes.
pub fn unpack(blob: &[u8], codec: &str, cap: usize) -> Result<Vec<u8>, String> {
    if blob.is_empty() {
        // Nothing stored, whatever the codec column says.
        return Ok(Vec::new());
    }
    match codec {
        RAW => Ok(blob.get(..cap.min(blob.len())).unwrap_or_default().to_vec()),
        ZSTD => {
            if blob.is_empty() {
                return Ok(Vec::new());
            }
            let decoded = catch_unwind(AssertUnwindSafe(|| {
                let decoder = ruzstd::decoding::StreamingDecoder::new(blob)
                    .map_err(|e| format!("bad zstd frame: {e}"))?;
                let mut out = Vec::new();
                let take = u64::try_from(cap).unwrap_or(u64::MAX);
                decoder
                    .take(take)
                    .read_to_end(&mut out)
                    .map_err(|e| format!("bad zstd data: {e}"))?;
                Ok(out)
            }));
            decoded.unwrap_or_else(|_| Err("zstd decoder failed".to_owned()))
        }
        other => Err(format!("unknown codec {other:?}")),
    }
}

/// Appends `line` to a transcript: `<tag>\t<text>\n`. Line texts never
/// contain `\n` (the runner splits on it).
pub fn push_line(out: &mut Vec<u8>, line: &OutputLine) {
    out.push(line.stream.tag());
    out.push(b'\t');
    out.extend_from_slice(line.text.as_bytes());
    out.push(b'\n');
}

/// Parses a transcript written by [`push_line`] (lossy on bad input).
pub fn read_lines(bytes: &[u8]) -> Vec<OutputLine> {
    bytes
        .split(|b| *b == b'\n')
        .filter(|l| !l.is_empty())
        .enumerate()
        .map(|(i, l)| {
            let (stream, text) = match l {
                [tag, b'\t', rest @ ..] => (Stream::from_tag(*tag), rest),
                other => (Stream::Stdout, other),
            };
            OutputLine {
                seq: i as u64,
                stream,
                text: String::from_utf8_lossy(text).into_owned(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_round_trips_and_falls_back_to_raw() {
        let text = "Nmap scan report for 10.0.0.1\n".repeat(500);
        let (blob, codec) = pack(text.as_bytes());
        assert_eq!(codec, ZSTD);
        assert!(blob.len() < text.len() / 4);
        assert_eq!(unpack(&blob, codec, usize::MAX).unwrap(), text.as_bytes());
        // Capped on the way out.
        assert_eq!(unpack(&blob, codec, 10).unwrap().len(), 10);
        // Incompressible input is stored raw.
        let noise: Vec<u8> = (0..64u8).collect();
        let (blob, codec) = pack(&noise);
        assert_eq!((blob.as_slice(), codec), (noise.as_slice(), RAW));
        assert_eq!(pack(b""), (Vec::new(), RAW));
    }

    #[test]
    fn unpack_rejects_damage_without_panicking() {
        assert!(unpack(b"not zstd at all", ZSTD, 100).is_err());
        let (mut blob, _) = pack("abc".repeat(1000).as_bytes());
        let n = blob.len();
        blob.truncate(n / 2);
        let _ = unpack(&blob, ZSTD, 100_000); // error or short, never a panic
        assert!(unpack(b"x", "lz4", 10).is_err());
    }

    #[test]
    fn transcript_lines_round_trip() {
        let lines = vec![
            OutputLine {
                seq: 0,
                stream: Stream::Stdout,
                text: "a\tb".into(),
            },
            OutputLine {
                seq: 1,
                stream: Stream::Stderr,
                text: "\u{1b}[31merr".into(),
            },
            OutputLine {
                seq: 2,
                stream: Stream::Info,
                text: String::new(),
            },
        ];
        let mut buf = Vec::new();
        for l in &lines {
            push_line(&mut buf, l);
        }
        assert_eq!(read_lines(&buf), lines, "empty lines keep their tag");
    }

    proptest::proptest! {
        #[test]
        fn any_bytes_round_trip(
            bytes in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..2048),
            repeat in 1usize..5,
        ) {
            let bytes = bytes.repeat(repeat);
            let (blob, codec) = pack(&bytes);
            proptest::prop_assert_eq!(unpack(&blob, codec, usize::MAX), Ok(bytes));
        }

        /// The database is a file someone else may have written.
        #[test]
        fn a_damaged_blob_never_panics_and_stays_capped(
            text in "[a-c\n]{64,512}",
            at in proptest::prelude::any::<proptest::sample::Index>(),
            byte in proptest::prelude::any::<u8>(),
        ) {
            let (mut blob, codec) = pack(text.as_bytes());
            let i = at.index(blob.len());
            blob[i] = byte;
            if let Ok(out) = unpack(&blob, codec, 100) {
                proptest::prop_assert!(out.len() <= 100);
            }
        }

        #[test]
        fn a_damaged_transcript_never_panics(
            bytes in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..512),
        ) {
            for (i, l) in read_lines(&bytes).iter().enumerate() {
                proptest::prop_assert_eq!(l.seq, i as u64);
                proptest::prop_assert!(!l.text.contains('\n'));
            }
        }
    }
}
