//! The piece codec: zstd where it pays, raw otherwise.
//!
//! [`pack`] stores a piece raw when
//!
//! - the caller's [`PackHint`] says its bytes are already compressed (a
//!   body under `Content-Encoding: gzip`, an image, an archive, a font);
//! - it is shorter than [`PackParams::min_len`] (a zstd frame has a fixed
//!   cost of about a dozen bytes, and most header lines are shorter);
//! - zstd saves less than [`PackParams::min_gain_pct`] percent (decoding
//!   costs time on every read; a few bytes saved do not pay for it).
//!
//! Compression goes through the job store's defensive wrapper
//! ([`crate::jobs::blob`]): `ruzstd`'s encoder runs under `catch_unwind`
//! and its frame is only kept if it decodes back to exactly the input
//! (not a prefix of it, not more), so a piece can always be read back. [`unpack`] treats stored bytes as untrusted: a
//! hard cap on the decoded size, an error (never a panic) for a bad frame.

use std::borrow::Cow;

use crate::jobs::blob;

/// How a piece's bytes are stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Codec {
    /// As they are.
    Raw,
    /// One zstd frame.
    Zstd,
}

impl Codec {
    /// The stored tag: `0` raw, `1` zstd.
    pub const fn as_u8(self) -> u8 {
        match self {
            Self::Raw => 0,
            Self::Zstd => 1,
        }
    }

    /// Reads a stored tag; `None` for one this build does not know.
    pub const fn from_u8(tag: u8) -> Option<Self> {
        match tag {
            0 => Some(Self::Raw),
            1 => Some(Self::Zstd),
            _ => None,
        }
    }
}

/// What the caller knows about a piece's bytes before packing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PackHint {
    /// Nothing known: try to compress.
    Unknown,
    /// Already compressed on the wire: store raw without trying.
    Compressed,
}

/// When [`pack`] compresses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PackParams {
    /// Pieces shorter than this stay raw.
    pub min_len: usize,
    /// Least saving, in percent of the raw length, for zstd to be kept.
    pub min_gain_pct: u8,
}

impl Default for PackParams {
    /// 64 B and 10 %.
    fn default() -> Self {
        Self {
            min_len: 64,
            min_gain_pct: 10,
        }
    }
}

/// Why a stored piece could not be decoded.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CodecError {
    /// The zstd frame is damaged.
    #[error("stored piece is not a valid zstd frame")]
    BadFrame,
    /// The piece decodes to more than the caller's cap.
    #[error("stored piece is larger than the {0}-byte limit")]
    TooLarge(usize),
    /// The piece does not decode to the length recorded for it.
    #[error("stored piece does not decode to its recorded {0} bytes")]
    WrongLength(usize),
}

/// Packs one piece: its stored bytes and their codec. Borrows the input
/// when it stays raw.
pub fn pack<'a>(piece: &'a [u8], hint: PackHint, params: &PackParams) -> (Cow<'a, [u8]>, Codec) {
    if hint == PackHint::Compressed || piece.len() < params.min_len.max(1) {
        return (Cow::Borrowed(piece), Codec::Raw);
    }
    let (packed, codec) = blob::pack(piece);
    if codec != blob::ZSTD {
        return (Cow::Borrowed(piece), Codec::Raw);
    }
    // Keep zstd only when `packed <= raw * (100 - gain) / 100`.
    let gain = u128::from(params.min_gain_pct.min(100));
    let limit = piece.len() as u128 * (100 - gain) / 100;
    if packed.len() as u128 <= limit {
        (Cow::Owned(packed), Codec::Zstd)
    } else {
        (Cow::Borrowed(piece), Codec::Raw)
    }
}

/// Decodes a stored piece to at most `cap` bytes; one that would be larger
/// is an error, not a truncated piece. Borrows the input when it is raw.
pub fn unpack(stored: &[u8], codec: Codec, cap: usize) -> Result<Cow<'_, [u8]>, CodecError> {
    match codec {
        Codec::Raw if stored.len() > cap => Err(CodecError::TooLarge(cap)),
        Codec::Raw => Ok(Cow::Borrowed(stored)),
        // A zstd frame is never empty (`jobs::blob` reads an empty blob as
        // "nothing stored"; a piece row is not that).
        Codec::Zstd if stored.is_empty() => Err(CodecError::BadFrame),
        Codec::Zstd => {
            // Ask for one byte more than allowed to tell "exactly cap"
            // from "more than cap".
            let out = blob::unpack(stored, blob::ZSTD, cap.saturating_add(1))
                .map_err(|_| CodecError::BadFrame)?;
            if out.len() > cap {
                return Err(CodecError::TooLarge(cap));
            }
            Ok(Cow::Owned(out))
        }
    }
}

/// Decodes a stored piece that must be exactly `expected_len` bytes long
/// (the length the store recorded for it): a shorter result (a truncated
/// frame) and a longer one are both errors.
pub fn unpack_exact(
    stored: &[u8],
    codec: Codec,
    expected_len: usize,
) -> Result<Cow<'_, [u8]>, CodecError> {
    let out = match unpack(stored, codec, expected_len) {
        Err(CodecError::TooLarge(_)) => return Err(CodecError::WrongLength(expected_len)),
        other => other?,
    };
    if out.len() == expected_len {
        Ok(out)
    } else {
        Err(CodecError::WrongLength(expected_len))
    }
}

/// The value of header `name` in a head line, if the line is that header.
fn header_value<'a>(line: &'a [u8], name: &[u8]) -> Option<&'a [u8]> {
    let (head, rest) = line.split_at_checked(name.len())?;
    if !head.eq_ignore_ascii_case(name) {
        return None;
    }
    let rest = rest.trim_ascii_start();
    rest.strip_prefix(b":").map(<[u8]>::trim_ascii)
}

/// Media types whose bodies are compressed by their format.
fn compressed_media_type(value: &[u8]) -> bool {
    const EXACT: &[&[u8]] = &[
        b"image/png",
        b"image/jpeg",
        b"image/jpg",
        b"image/gif",
        b"image/webp",
        b"image/avif",
        b"image/heic",
        b"image/heif",
        b"image/jxl",
        b"font/woff",
        b"font/woff2",
        b"application/font-woff",
        b"application/font-woff2",
        b"application/zip",
        b"application/gzip",
        b"application/x-gzip",
        b"application/zstd",
        b"application/x-brotli",
        b"application/x-bzip2",
        b"application/x-xz",
        b"application/x-7z-compressed",
        b"application/vnd.rar",
        b"application/x-rar-compressed",
        b"application/java-archive",
        b"application/epub+zip",
        b"application/vnd.android.package-archive",
    ];
    const PREFIX: &[&[u8]] = &[
        b"video/",
        b"audio/mpeg",
        b"audio/mp4",
        b"audio/aac",
        b"audio/ogg",
        b"audio/opus",
        b"audio/webm",
        // Office documents are zip containers.
        b"application/vnd.openxmlformats-officedocument",
        b"application/vnd.oasis.opendocument",
    ];
    let media = value.split(|&b| b == b';').next().unwrap_or_default();
    let media = media.trim_ascii().to_ascii_lowercase();
    let media = media.as_slice();
    EXACT.contains(&media) || PREFIX.iter().any(|p| media.starts_with(p))
}

/// True when the head says the body is already compressed on the wire: a
/// `Content-Encoding` other than `identity` (gzip, br, zstd, deflate, …),
/// or a `Content-Type` whose format compresses itself (images, archives,
/// web fonts, video and compressed audio). Reads header lines only; `head`
/// may be the whole message.
pub fn wire_compressed(head: &[u8]) -> bool {
    let end = super::head::head_end(head);
    let head = head.get(..end).unwrap_or(head);
    head.split(|&b| b == b'\n').skip(1).any(|line| {
        if let Some(value) = header_value(line, b"content-encoding") {
            return value
                .split(|&b| b == b',')
                .map(<[u8]>::trim_ascii)
                .any(|coding| !coding.is_empty() && !coding.eq_ignore_ascii_case(b"identity"));
        }
        header_value(line, b"content-type").is_some_and(compressed_media_type)
    })
}

/// True when `body` starts with the magic number of a compressed format
/// (gzip, zstd, zip, bzip2, xz, 7z, rar, PNG, JPEG, GIF, WebP, WOFF/WOFF2,
/// MP4-family, Ogg, Matroska/WebM).
pub fn magic_compressed(body: &[u8]) -> bool {
    const MAGIC: &[&[u8]] = &[
        b"\x1f\x8b",
        b"\x28\xb5\x2f\xfd",
        b"PK\x03\x04",
        b"BZh",
        b"\xfd7zXZ\x00",
        b"7z\xbc\xaf\x27\x1c",
        b"Rar!\x1a\x07",
        b"\x89PNG\r\n\x1a\n",
        b"\xff\xd8\xff",
        b"GIF87a",
        b"GIF89a",
        b"wOFF",
        b"wOF2",
        b"OggS",
        b"\x1a\x45\xdf\xa3",
    ];
    if MAGIC.iter().any(|m| body.starts_with(m)) {
        return true;
    }
    // RIFF....WEBP and the ISO media `ftyp` box at offset 4.
    (body.starts_with(b"RIFF") && body.get(8..12) == Some(b"WEBP"))
        || body.get(4..8) == Some(b"ftyp")
}

/// The hint for the body pieces of a message with this head and body.
pub fn hint_for(head: &[u8], body: &[u8]) -> PackHint {
    if wire_compressed(head) || magic_compressed(body) {
        PackHint::Compressed
    } else {
        PackHint::Unknown
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    const CAP: usize = 1 << 20;

    #[test]
    fn text_is_compressed_and_round_trips() {
        let text = "<li class=\"item\">a list entry</li>\n".repeat(200);
        let (stored, codec) = pack(text.as_bytes(), PackHint::Unknown, &PackParams::default());
        assert_eq!(codec, Codec::Zstd);
        assert!(stored.len() < text.len() / 4);
        assert_eq!(
            unpack(&stored, codec, CAP).unwrap().as_ref(),
            text.as_bytes()
        );
    }

    #[test]
    fn raw_when_hinted_short_or_not_worth_it() {
        let text = "abcabcabc ".repeat(100);
        let p = PackParams::default();
        // Hinted as compressed: not even tried.
        let (stored, codec) = pack(text.as_bytes(), PackHint::Compressed, &p);
        assert_eq!(codec, Codec::Raw);
        assert!(matches!(stored, Cow::Borrowed(_)));
        // Shorter than min_len.
        let short = b"Host: example.test\r\n";
        assert_eq!(pack(short, PackHint::Unknown, &p).1, Codec::Raw);
        let all = PackParams {
            min_len: 0,
            min_gain_pct: 0,
        };
        assert_eq!(pack(b"", PackHint::Unknown, &all).1, Codec::Raw);
        // A longer minimum keeps a compressible piece raw.
        let long = PackParams { min_len: 5000, ..p };
        assert_eq!(
            pack(text.as_bytes(), PackHint::Unknown, &long).1,
            Codec::Raw
        );
        // Noise does not reach the gain.
        let noise: Vec<u8> = (1..=4096u64)
            .map(|i| {
                let x = i.wrapping_mul(0x9E37_79B9_7F4A_7C15);
                ((x ^ (x >> 29)).wrapping_mul(0xBF58_476D_1CE4_E5B9) >> 56) as u8
            })
            .collect();
        let (stored, codec) = pack(&noise, PackHint::Unknown, &p);
        assert_eq!(codec, Codec::Raw);
        assert_eq!(stored.as_ref(), noise.as_slice());
        // An impossible gain keeps everything raw.
        let never = PackParams {
            min_len: 0,
            min_gain_pct: 100,
        };
        assert_eq!(
            pack(text.as_bytes(), PackHint::Unknown, &never).1,
            Codec::Raw
        );
    }

    #[test]
    fn unpack_is_capped_and_survives_damage() {
        let text = "0123456789".repeat(1000);
        let (stored, codec) = pack(text.as_bytes(), PackHint::Unknown, &PackParams::default());
        assert_eq!(codec, Codec::Zstd);
        assert_eq!(
            unpack(&stored, codec, text.len()).unwrap().len(),
            text.len()
        );
        assert_eq!(
            unpack(&stored, codec, text.len() - 1),
            Err(CodecError::TooLarge(text.len() - 1))
        );
        assert_eq!(unpack(b"abcd", Codec::Raw, 3), Err(CodecError::TooLarge(3)));
        assert_eq!(unpack(b"abcd", Codec::Raw, 4).unwrap().as_ref(), b"abcd");
        assert_eq!(
            unpack(b"definitely not zstd", Codec::Zstd, CAP),
            Err(CodecError::BadFrame)
        );
        // A truncated frame: an error or a short piece, never a panic.
        let cut = stored.get(..stored.len() / 2).unwrap();
        let _ = unpack(cut, Codec::Zstd, CAP);
        assert_eq!(Codec::from_u8(Codec::Zstd.as_u8()), Some(Codec::Zstd));
        assert_eq!(Codec::from_u8(Codec::Raw.as_u8()), Some(Codec::Raw));
        assert_eq!(Codec::from_u8(9), None);
    }

    /// A compressible input of `len` bytes that is not one repeated block.
    fn text(len: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(len + 64);
        let mut i = 0u32;
        while out.len() < len {
            let line = format!("<li id=\"row-{i}\">entry {}</li>\n", i.wrapping_mul(7919));
            out.extend_from_slice(line.as_bytes());
            i += 1;
        }
        out.truncate(len);
        out
    }

    fn zstd(bytes: &[u8]) -> Vec<u8> {
        ruzstd::encoding::compress_to_vec(bytes, ruzstd::encoding::CompressionLevel::Fastest)
    }

    #[test]
    fn pack_rejects_overlong_frame() {
        let piece = text(3000);
        let mut longer = piece.clone();
        longer.extend_from_slice(b"and then more than the piece");
        let (exact, overlong) = (zstd(&piece), zstd(&longer));
        // The check `pack` keeps a frame by: exactly the piece.
        assert!(blob::frame_is_exactly(&exact, &piece));
        assert!(
            !blob::frame_is_exactly(&overlong, &piece),
            "decodes to more"
        );
        assert!(!blob::frame_is_exactly(&exact, &longer), "decodes to less");
        assert!(!blob::frame_is_exactly(b"", &piece));
        // And reading with the recorded length refuses it too.
        assert_eq!(
            unpack_exact(&overlong, Codec::Zstd, piece.len()),
            Err(CodecError::WrongLength(piece.len()))
        );
        // What `pack` returns always reads back exactly.
        let (stored, codec) = pack(&piece, PackHint::Unknown, &PackParams::default());
        assert_eq!(codec, Codec::Zstd);
        assert_eq!(
            unpack_exact(&stored, codec, piece.len()).unwrap().as_ref(),
            piece
        );
    }

    /// The offset just after the first block of a zstd frame.
    fn first_block_end(frame: &[u8]) -> usize {
        let descriptor = frame[4];
        let single_segment = descriptor & 0x20 != 0;
        let dict = [0, 1, 2, 4][usize::from(descriptor & 3)];
        let content_size = match descriptor >> 6 {
            0 => usize::from(single_segment),
            1 => 2,
            2 => 4,
            _ => 8,
        };
        let header = 5 + usize::from(!single_segment) + dict + content_size;
        let word = u32::from_le_bytes([frame[header], frame[header + 1], frame[header + 2], 0]);
        let size = (word >> 3) as usize;
        // An RLE block (type 1) stores one byte whatever its size.
        header + 3 + if (word >> 1) & 3 == 1 { 1 } else { size }
    }

    #[test]
    fn unpack_exact_wants_the_recorded_length() {
        // Raw: the stored bytes are the piece.
        assert_eq!(
            unpack_exact(b"abc", Codec::Raw, 3).unwrap().as_ref(),
            b"abc"
        );
        for wrong in [2, 4] {
            assert_eq!(
                unpack_exact(b"abc", Codec::Raw, wrong),
                Err(CodecError::WrongLength(wrong))
            );
        }
        assert_eq!(unpack_exact(b"", Codec::Raw, 0).unwrap().as_ref(), b"");
        // An empty stored value is not a zstd frame, whatever the length.
        assert_eq!(unpack(b"", Codec::Zstd, CAP), Err(CodecError::BadFrame));
        assert_eq!(unpack_exact(b"", Codec::Zstd, 0), Err(CodecError::BadFrame));
        // A frame of several blocks, cut at the end of its first block:
        // what is left is well-formed as far as it goes.
        let piece = text(400 * 1024);
        let frame = zstd(&piece);
        assert_eq!(
            unpack_exact(&frame, Codec::Zstd, piece.len())
                .unwrap()
                .as_ref(),
            piece
        );
        let cut = first_block_end(&frame);
        assert!(cut > 16 && cut < frame.len(), "{cut} of {}", frame.len());
        let truncated = &frame[..cut];
        assert!(unpack_exact(truncated, Codec::Zstd, piece.len()).is_err());
        // Whatever the plain reader makes of it, it is never the piece.
        assert_ne!(
            unpack(truncated, Codec::Zstd, CAP).ok().as_deref(),
            Some(piece.as_slice())
        );
        // One byte off in either direction.
        for wrong in [piece.len() - 1, piece.len() + 1] {
            assert_eq!(
                unpack_exact(&frame, Codec::Zstd, wrong),
                Err(CodecError::WrongLength(wrong))
            );
        }
    }

    #[test]
    fn wire_compression_is_read_from_the_head() {
        let yes: &[&[u8]] = &[
            b"HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\n\r\n",
            b"HTTP/1.1 200 OK\r\ncontent-encoding:br\r\n\r\n",
            b"HTTP/1.1 200 OK\nCONTENT-ENCODING : identity, zstd\n\n",
            b"HTTP/1.1 200 OK\r\nContent-Encoding: deflate\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nContent-Type: image/png\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nContent-Type: Font/WOFF2; q=1\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nContent-Type: application/zip\r\n\r\n",
            b"POST /u HTTP/1.1\r\nContent-Encoding: gzip\r\n\r\n",
        ];
        for head in yes {
            assert!(wire_compressed(head), "{}", String::from_utf8_lossy(head));
        }
        let no: &[&[u8]] = &[
            b"",
            b"HTTP/1.1 200 OK\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nContent-Encoding: identity\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nContent-Encoding:\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nContent-Type: image/svg+xml\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nX-Content-Encoding: gzip\r\n\r\n",
            // In the body, not the head.
            b"HTTP/1.1 200 OK\r\n\r\nContent-Encoding: gzip\r\n",
            // The start line is not a header.
            b"Content-Encoding: gzip\r\n\r\n",
        ];
        for head in no {
            assert!(!wire_compressed(head), "{}", String::from_utf8_lossy(head));
        }
    }

    #[test]
    fn magic_numbers() {
        assert!(magic_compressed(b"\x1f\x8b\x08\0\0"));
        assert!(magic_compressed(b"\x89PNG\r\n\x1a\n...."));
        assert!(magic_compressed(b"wOF2\0\x01"));
        assert!(magic_compressed(b"RIFF\x10\0\0\0WEBPVP8 "));
        assert!(magic_compressed(b"\0\0\0\x20ftypisom"));
        assert!(!magic_compressed(b""));
        assert!(!magic_compressed(b"<!doctype html>"));
        assert!(!magic_compressed(b"RIFF\x10\0\0\0WAVEfmt "));
        assert_eq!(
            hint_for(b"HTTP/1.1 200 OK\r\n\r\n", b"\x1f\x8b\x08"),
            PackHint::Compressed
        );
        assert_eq!(
            hint_for(b"HTTP/1.1 200 OK\r\n\r\n", b"{\"a\":1}"),
            PackHint::Unknown
        );
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(96))]

        #[test]
        fn pack_then_unpack_is_the_input(
            noise in proptest::collection::vec(proptest::num::u8::ANY, 0..600),
            word in proptest::collection::vec(proptest::num::u8::ANY, 1..12),
            repeats in 0usize..120,
            min_len in 0usize..200,
            gain in 0u8..=100,
            hinted in proptest::bool::ANY,
        ) {
            // Noise followed by a repeated word: both codecs turn up.
            let mut data = noise;
            for _ in 0..repeats {
                data.extend_from_slice(&word);
            }
            let params = PackParams { min_len, min_gain_pct: gain };
            let hint = if hinted { PackHint::Compressed } else { PackHint::Unknown };
            let (stored, codec) = pack(&data, hint, &params);
            proptest::prop_assert!(stored.len() <= data.len());
            let back = unpack(&stored, codec, data.len()).unwrap();
            proptest::prop_assert_eq!(back.as_ref(), data.as_slice());
        }

        #[test]
        fn unpacking_garbage_never_panics(
            bytes in proptest::collection::vec(proptest::num::u8::ANY, 0..200),
        ) {
            // A valid frame magic in front of garbage, too.
            let mut framed = vec![0x28, 0xb5, 0x2f, 0xfd];
            framed.extend_from_slice(&bytes);
            for input in [&bytes, &framed] {
                if let Ok(out) = unpack(input, Codec::Zstd, 4096) {
                    proptest::prop_assert!(out.len() <= 4096);
                }
            }
        }

        #[test]
        fn header_sniffing_never_panics(
            bytes in crate::pieces::head::tests::messy_bytes(),
        ) {
            let _ = wire_compressed(&bytes);
            let _ = magic_compressed(&bytes);
        }
    }
}
