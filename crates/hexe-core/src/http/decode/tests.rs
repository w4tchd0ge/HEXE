//! Tests for the decoded body view (R1): chunk framing, codings, caps, bombs.

use std::io::Write;
use std::time::{Duration, Instant};

use flate2::write::{DeflateEncoder, GzEncoder, ZlibEncoder};
use flate2::Compression;
use proptest::prelude::*;

use super::*;
use crate::http::{SkipReason, TokenizeStatus};

const MIB: usize = 1024 * 1024;

fn resp(headers: &str, body: &[u8]) -> HttpMessage {
    let mut raw = format!("HTTP/1.1 200 OK\r\n{headers}\r\n").into_bytes();
    raw.extend_from_slice(body);
    HttpMessage::response(raw)
}

fn decode(m: &HttpMessage) -> DecodedBody {
    decode_body(m, &DecodeLimits::default())
}

fn limit(n: usize) -> DecodeLimits {
    DecodeLimits {
        max_output: n as u64,
    }
}

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut e = GzEncoder::new(Vec::new(), Compression::fast());
    e.write_all(data).unwrap_or_else(|e| panic!("{e}"));
    e.finish().unwrap_or_else(|e| panic!("{e}"))
}

fn zlib(data: &[u8]) -> Vec<u8> {
    let mut e = ZlibEncoder::new(Vec::new(), Compression::fast());
    e.write_all(data).unwrap_or_else(|e| panic!("{e}"));
    e.finish().unwrap_or_else(|e| panic!("{e}"))
}

fn raw_deflate(data: &[u8]) -> Vec<u8> {
    let mut e = DeflateEncoder::new(Vec::new(), Compression::fast());
    e.write_all(data).unwrap_or_else(|e| panic!("{e}"));
    e.finish().unwrap_or_else(|e| panic!("{e}"))
}

fn br(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut w = brotli::CompressorWriter::new(&mut out, 4096, 5, 22);
        w.write_all(data).unwrap_or_else(|e| panic!("{e}"));
    }
    out
}

fn zstd(data: &[u8]) -> Vec<u8> {
    ruzstd::encoding::compress_to_vec(data, ruzstd::encoding::CompressionLevel::Fastest)
}

/// A hand-built zstd frame of `blocks` RLE blocks of 128 KiB each: a
/// 4-byte-per-128-KiB bomb.
fn zstd_rle_bomb(blocks: usize) -> Vec<u8> {
    let mut v = vec![0x28, 0xB5, 0x2F, 0xFD];
    v.push(0x00); // FHD: no content size, window descriptor follows
    v.push((17 - 10) << 3); // window 128 KiB
    for i in 0..blocks {
        let last = u32::from(i + 1 == blocks);
        let hdr = (128 * 1024u32) << 3 | 1 << 1 | last;
        v.extend_from_slice(&hdr.to_le_bytes()[..3]);
        v.push(b'A');
    }
    v
}

fn chunk(parts: &[&[u8]]) -> Vec<u8> {
    let mut v = Vec::new();
    for p in parts {
        v.extend_from_slice(format!("{:x}\r\n", p.len()).as_bytes());
        v.extend_from_slice(p);
        v.extend_from_slice(b"\r\n");
    }
    v.extend_from_slice(b"0\r\n\r\n");
    v
}

fn dechunk_str(body: &str) -> Dechunked {
    dechunk(body.as_bytes(), Span::new(0, body.len()), usize::MAX)
}

// ---- chunked framing -------------------------------------------------------

#[test]
fn dechunk_basic_with_extensions_and_trailers() {
    let body = "4;name=\"x\"\r\nWiki\r\n5 ; a=b\r\npedia\r\nE\r\n in\r\n\r\nchunks.\r\n0;last\r\nExpires: never\r\nX-T:\tv \r\n\r\nEXTRA";
    let d = dechunk_str(body);
    assert_eq!(d.error, None);
    assert_eq!(d.data, b"Wikipedia in\r\n\r\nchunks.");
    assert_eq!(d.info.chunks, 3);
    assert!(d.info.complete);
    let t: Vec<(String, String)> = d
        .info
        .trailers
        .iter()
        .map(|t| {
            (
                String::from_utf8_lossy(t.name.slice(body.as_bytes())).into_owned(),
                String::from_utf8_lossy(t.value.slice(body.as_bytes())).into_owned(),
            )
        })
        .collect();
    assert_eq!(
        t,
        vec![
            ("Expires".into(), "never".into()),
            ("X-T".into(), "v".into())
        ]
    );
    assert_eq!(d.info.excess.slice(body.as_bytes()), b"EXTRA");
}

#[test]
fn dechunk_offsets_are_absolute() {
    let m = resp("Transfer-Encoding: chunked\r\n", b"3\r\nabc\r\nzz\r\n");
    let start = m.body_span().start;
    let d = dechunk(m.as_bytes(), m.body_span(), usize::MAX);
    assert_eq!(d.data, b"abc");
    assert_eq!(
        d.error,
        Some(ChunkedError::InvalidChunkSize { offset: start + 8 })
    );
}

#[test]
fn chunk_size_overflow_is_an_error() {
    let d = dechunk_str("ffffffffffffffffff\r\nabc\r\n0\r\n\r\n");
    assert_eq!(d.error, Some(ChunkedError::ChunkSizeOverflow { offset: 0 }));
    assert!(d.data.is_empty());
    // 16 digits fit in u64 but not in the input: EOF, no huge allocation.
    let d = dechunk_str("ffffffffffffffff\r\nabc");
    assert!(matches!(
        d.error,
        Some(ChunkedError::UnexpectedEof { .. } | ChunkedError::ChunkSizeOverflow { .. })
    ));
    assert!(d.data.len() <= 3);
    // Leading zeros are fine.
    let d = dechunk_str("00000000000000000000003\r\nabc\r\n0\r\n\r\n");
    assert_eq!((d.error, d.data.as_slice()), (None, &b"abc"[..]));
}

#[test]
fn odd_chunk_sizes_are_rejected() {
    for (body, offset) in [
        ("-5\r\nabcde\r\n0\r\n\r\n", 0),
        ("+5\r\nabcde\r\n0\r\n\r\n", 0),
        ("0x5\r\nabcde\r\n0\r\n\r\n", 1),
        (" 5\r\nabcde\r\n0\r\n\r\n", 0),
        ("5 junk\r\nabcde\r\n0\r\n\r\n", 2),
        ("5g\r\nabcde\r\n0\r\n\r\n", 1),
        ("\r\nabcde\r\n0\r\n\r\n", 0),
    ] {
        let d = dechunk_str(body);
        assert_eq!(
            d.error,
            Some(ChunkedError::InvalidChunkSize { offset }),
            "{body:?}"
        );
    }
}

#[test]
fn line_ending_variants() {
    let lenient = |body: &str, kind, offset, data: &[u8]| {
        let d = dechunk_str(body);
        assert_eq!(d.error, None, "{body:?}");
        assert!(d.info.complete, "{body:?}");
        assert_eq!(d.data, data, "{body:?}");
        assert_eq!(d.info.lenient, Some(Leniency { kind, offset }), "{body:?}");
    };
    // Bare LF after the size, after the data, as the final line, everywhere
    // (what the proxy's response reader accepts; QA R1).
    lenient("3\nabc\r\n0\r\n\r\n", LeniencyKind::BareLf, 1, b"abc");
    lenient("3\r\nabc\n0\r\n\r\n", LeniencyKind::BareLf, 6, b"abc");
    lenient("3\r\nabc\r\n0\r\n\n", LeniencyKind::BareLf, 11, b"abc");
    lenient("3\nabc\n0\nX: y\n\n", LeniencyKind::BareLf, 1, b"abc");
    // Whitespace after the size without an extension.
    lenient(
        "3 \t\r\nabc\r\n0\r\n\r\n",
        LeniencyKind::SizeWhitespace,
        1,
        b"abc",
    );
    // The final empty line is missing (after the last chunk or a trailer).
    lenient(
        "3\r\nabc\r\n0\r\n",
        LeniencyKind::MissingFinalCrlf,
        11,
        b"abc",
    );
    lenient(
        "3\r\nabc\r\n0\r\nX: y\r\n",
        LeniencyKind::MissingFinalCrlf,
        17,
        b"abc",
    );
    // RFC-exact framing reports no leniency.
    assert_eq!(dechunk_str("3\r\nabc\r\n0\r\n\r\n").info.lenient, None);

    // Bare CR stays an error: parsers disagree on it.
    let d = dechunk_str("3\rabc\r\n0\r\n\r\n");
    assert_eq!(d.error, Some(ChunkedError::BareLineEnding { offset: 1 }));
    let d = dechunk_str("3;a\rb\r\nabc\r\n0\r\n\r\n");
    assert_eq!(d.error, Some(ChunkedError::BareLineEnding { offset: 3 }));
    // Data longer than declared.
    let d = dechunk_str("3\r\nabcd\r\n0\r\n\r\n");
    assert_eq!(d.error, Some(ChunkedError::MissingDataCrlf { offset: 6 }));
    // CRLF inside data is data.
    let d = dechunk_str("2\r\n\r\n\r\n0\r\n\r\n");
    assert_eq!((d.error, d.data.as_slice()), (None, &b"\r\n"[..]));
}

#[test]
fn truncated_framing_is_eof() {
    for body in [
        "",
        "3",
        "3\r",
        "3\r\nab",
        "3\r\nabc",
        "3\r\nabc\r",
        "3\r\nabc\r\n",
        "3\r\nabc\r\n0",
        "3\r\nabc\r\n0\r\nX: y",
        "3\r\nabc\r\n0\r\n\r",
    ] {
        let d = dechunk_str(body);
        assert_eq!(
            d.error,
            Some(ChunkedError::UnexpectedEof { offset: body.len() }),
            "{body:?}"
        );
        assert!(!d.info.complete);
        assert!(b"abc".starts_with(&d.data), "{body:?}");
    }
}

#[test]
fn invalid_trailers() {
    for body in [
        "0\r\nnocolon\r\n\r\n",
        "0\r\n: v\r\n\r\n",
        "0\r\nbad name: v\r\n\r\n",
    ] {
        let d = dechunk_str(body);
        assert_eq!(
            d.error,
            Some(ChunkedError::InvalidTrailer { offset: 3 }),
            "{body:?}"
        );
    }
}

#[test]
fn dechunk_cap_truncates_but_validates() {
    let body = chunk(&[b"hello", b"world"]);
    let d = dechunk(&body, Span::new(0, body.len()), 7);
    assert!(d.truncated);
    assert_eq!(d.data, b"hellowo");
    assert_eq!(d.error, None);
    assert!(d.info.complete);
}

// ---- decode_body -----------------------------------------------------------

#[test]
fn plain_body_is_identity() {
    let m = resp("Content-Type: text/plain\r\n", b"hello");
    let d = decode(&m);
    assert!(d.is_complete() && d.is_identity());
    assert_eq!(d.bytes, b"hello");
    assert!(d.remaining.is_empty() && d.chunked.is_none());
}

#[test]
fn each_coding_round_trips() {
    let data = b"{\"hello\":\"world\"} ".repeat(100);
    for (header, body, step) in [
        ("gzip", gzip(&data), DecodeStep::Gzip),
        ("x-gzip", gzip(&data), DecodeStep::Gzip),
        ("deflate", zlib(&data), DecodeStep::Deflate { zlib: true }),
        (
            "deflate",
            raw_deflate(&data),
            DecodeStep::Deflate { zlib: false },
        ),
        ("br", br(&data), DecodeStep::Brotli),
        ("zstd", zstd(&data), DecodeStep::Zstd),
        ("ZSTD", zstd(&data), DecodeStep::Zstd),
    ] {
        let m = resp(&format!("Content-Encoding: {header}\r\n"), &body);
        let d = decode(&m);
        assert_eq!(d.status, DecodeStatus::Complete, "{header}");
        assert_eq!(d.steps, vec![step], "{header}");
        assert_eq!(d.bytes, data, "{header}");
        assert!(d.remaining.is_empty());
    }
}

#[test]
fn identity_coding_is_ignored() {
    let m = resp("Content-Encoding: identity\r\n", b"plain");
    let d = decode(&m);
    assert!(d.is_complete() && d.is_identity());
    assert_eq!(d.bytes, b"plain");
}

#[test]
fn nested_codings_reverse_in_order() {
    let data = b"nested payload ".repeat(50);
    // Applied gzip first, then br: decode br, then gzip.
    let body = br(&gzip(&data));
    let m = resp("Content-Encoding: gzip, br\r\n", &body);
    let d = decode(&m);
    assert_eq!(d.status, DecodeStatus::Complete);
    assert_eq!(d.steps, vec![DecodeStep::Brotli, DecodeStep::Gzip]);
    assert_eq!(d.bytes, data);

    // Split across two header lines, plus chunked framing.
    let body = chunk(&[&zstd(&gzip(&data))]);
    let m = resp(
        "Content-Encoding: gzip\r\nContent-Encoding: zstd\r\nTransfer-Encoding: chunked\r\n",
        &body,
    );
    let d = decode(&m);
    assert_eq!(d.status, DecodeStatus::Complete);
    assert_eq!(
        d.steps,
        vec![DecodeStep::Dechunk, DecodeStep::Zstd, DecodeStep::Gzip]
    );
    assert_eq!(d.bytes, data);
}

#[test]
fn chunked_gzip_split_mid_stream() {
    let data = b"0123456789".repeat(1000);
    let gz = gzip(&data);
    let (a, b) = gz.split_at(gz.len() / 2);
    let m = resp(
        "Transfer-Encoding: chunked\r\nContent-Encoding: gzip\r\n",
        &chunk(&[a, b]),
    );
    let d = decode(&m);
    assert!(d.is_complete());
    assert_eq!(d.bytes, data);
    assert_eq!(d.chunked.as_ref().map(|c| c.chunks), Some(2));
}

#[test]
fn unknown_coding_stops_and_reports() {
    let data = b"inner";
    // `foo` applied last: nothing can be decoded.
    let m = resp("Content-Encoding: gzip, foo\r\n", &gzip(data));
    let d = decode(&m);
    assert_eq!(
        d.status,
        DecodeStatus::Unsupported(ContentCoding::Other("foo".into()))
    );
    assert!(d.steps.is_empty());
    assert_eq!(
        d.remaining,
        vec![ContentCoding::Gzip, ContentCoding::Other("foo".into())]
    );
    assert_eq!(d.bytes, m.body());

    // `foo` applied first: gzip is undone, foo remains.
    let m = resp("Content-Encoding: foo, gzip\r\n", &gzip(data));
    let d = decode(&m);
    assert_eq!(
        d.status,
        DecodeStatus::Unsupported(ContentCoding::Other("foo".into()))
    );
    assert_eq!(d.steps, vec![DecodeStep::Gzip]);
    assert_eq!(d.remaining, vec![ContentCoding::Other("foo".into())]);
    assert_eq!(d.bytes, data);

    let m = resp("Content-Encoding: compress\r\n", b"\x1f\x9d\x90");
    assert_eq!(
        decode(&m).status,
        DecodeStatus::Unsupported(ContentCoding::Compress)
    );
}

#[test]
fn garbage_keeps_the_input() {
    for coding in ["gzip", "deflate", "br", "zstd"] {
        let m = resp(
            &format!("Content-Encoding: {coding}\r\n"),
            b"<html>not compressed at all</html>",
        );
        let d = decode(&m);
        assert!(
            matches!(
                d.status,
                DecodeStatus::Failed(BodyDecodeError::Corrupt { .. })
            ),
            "{coding}: {:?}",
            d.status
        );
        assert!(d.steps.is_empty(), "{coding}");
        assert_eq!(d.remaining.len(), 1, "{coding}");
        assert_eq!(d.bytes, m.body(), "{coding}");
    }
}

#[test]
fn truncated_streams_yield_a_prefix() {
    let data: Vec<u8> = (0..200_000u32).flat_map(|i| i.to_le_bytes()).collect();
    for (coding, enc) in [
        ("gzip", gzip(&data)),
        ("br", br(&data)),
        ("zstd", zstd(&data)),
        ("deflate", zlib(&data)),
    ] {
        let cut = enc.get(..enc.len() * 3 / 4).unwrap_or_default();
        let m = resp(&format!("Content-Encoding: {coding}\r\n"), cut);
        let d = decode(&m);
        assert!(
            matches!(d.status, DecodeStatus::Failed(_)),
            "{coding}: {:?}",
            d.status
        );
        assert!(data.starts_with(&d.bytes), "{coding}: not a prefix");
    }
}

#[test]
fn chunked_framing_error_still_decodes_prefix() {
    let data = b"abcdefgh".repeat(10);
    let mut body = format!("{:x}\r\n", 5).into_bytes();
    body.extend_from_slice(b"hello\r\n");
    // Missing final chunk.
    let m = resp("Transfer-Encoding: chunked\r\n", &body);
    let d = decode(&m);
    assert_eq!(d.bytes, b"hello");
    assert_eq!(d.steps, vec![DecodeStep::Dechunk]);
    assert!(matches!(
        d.status,
        DecodeStatus::Failed(BodyDecodeError::Chunked(ChunkedError::UnexpectedEof { .. }))
    ));

    // Broken before any data: the raw body is shown.
    let m = resp("Transfer-Encoding: chunked\r\n", b"zz\r\nhello");
    let d = decode(&m);
    assert!(d.steps.is_empty());
    assert_eq!(d.bytes, b"zz\r\nhello");

    // Framing cut inside gzip: chunk error wins, prefix of the data.
    let gz = gzip(&data);
    let mut body = format!("{:x}\r\n", gz.len()).into_bytes();
    body.extend_from_slice(gz.get(..gz.len() - 4).unwrap_or_default());
    let m = resp(
        "Transfer-Encoding: chunked\r\nContent-Encoding: gzip\r\n",
        &body,
    );
    let d = decode(&m);
    assert!(matches!(
        d.status,
        DecodeStatus::Failed(BodyDecodeError::Chunked(_))
    ));
    assert!(data.starts_with(&d.bytes));
}

#[test]
fn empty_encoded_body_is_empty() {
    let m = resp("Content-Encoding: gzip\r\nContent-Length: 0\r\n", b"");
    let d = decode(&m);
    assert!(d.is_complete());
    assert!(d.bytes.is_empty() && d.remaining.is_empty());
}

#[test]
fn zstd_multiple_and_skippable_frames() {
    let mut body = zstd(b"first ");
    // Skippable frame with a 3-byte payload.
    body.extend_from_slice(&[0x5A, 0x2A, 0x4D, 0x18, 3, 0, 0, 0, 1, 2, 3]);
    body.extend_from_slice(&zstd(b"second"));
    let m = resp("Content-Encoding: zstd\r\n", &body);
    let d = decode(&m);
    assert_eq!(d.status, DecodeStatus::Complete);
    assert_eq!(d.bytes, b"first second");

    // Truncated skippable frame.
    let mut body = zstd(b"x");
    body.extend_from_slice(&[0x50, 0x2A, 0x4D, 0x18, 9, 0, 0, 0, 1]);
    let d = decode(&resp("Content-Encoding: zstd\r\n", &body));
    assert!(matches!(d.status, DecodeStatus::Failed(_)));
    assert_eq!(d.bytes, b"x");
}

#[test]
fn gzip_members() {
    let gz = |b: &[u8]| decode(&resp("Content-Encoding: gzip\r\n", b));
    let mut two = gzip(b"first ");
    two.extend_from_slice(&gzip(b"second"));
    let d = gz(&two);
    assert_eq!(
        (d.status, d.bytes.as_slice()),
        (DecodeStatus::Complete, &b"first second"[..])
    );

    // Junk after a member: the member's bytes, then Failed.
    let mut junk = gzip(b"first");
    junk.extend_from_slice(b"\0\0junk");
    let d = gz(&junk);
    assert!(
        matches!(d.status, DecodeStatus::Failed(_)),
        "{:?}",
        d.status
    );
    assert_eq!(d.bytes, b"first");

    // A bad CRC in the second member is caught.
    let mut bad = gzip(b"first ");
    let mut second = gzip(b"second");
    let n = second.len();
    second[n - 8] ^= 0xff;
    bad.extend_from_slice(&second);
    let d = gz(&bad);
    assert!(
        matches!(d.status, DecodeStatus::Failed(_)),
        "{:?}",
        d.status
    );
    assert!(b"first second".starts_with(&d.bytes));
}

#[test]
fn member_and_frame_floods_are_capped() {
    // QA R1: 8 MiB of empty gzip members took ~4 s (a reset per member).
    let x = gzip(b"x");
    let d = decode(&resp("Content-Encoding: gzip\r\n", &x.repeat(MAX_MEMBERS)));
    assert_eq!(d.status, DecodeStatus::Complete);
    assert_eq!(d.bytes.len(), MAX_MEMBERS);
    let d = decode(&resp(
        "Content-Encoding: gzip\r\n",
        &x.repeat(MAX_MEMBERS + 1),
    ));
    assert!(
        matches!(&d.status, DecodeStatus::Failed(BodyDecodeError::Corrupt { detail, .. }) if detail.contains("gzip members")),
        "{:?}",
        d.status
    );
    assert_eq!(d.bytes, vec![b'x'; MAX_MEMBERS]);

    let z = zstd(b"x");
    let d = decode(&resp("Content-Encoding: zstd\r\n", &z.repeat(MAX_MEMBERS)));
    assert_eq!(
        (d.status, d.bytes.len()),
        (DecodeStatus::Complete, MAX_MEMBERS)
    );
    // Skippable frames count too.
    let mut body = z.repeat(MAX_MEMBERS);
    body.extend_from_slice(&[0x50, 0x2A, 0x4D, 0x18, 0, 0, 0, 0]);
    let d = decode(&resp("Content-Encoding: zstd\r\n", &body));
    assert!(
        matches!(&d.status, DecodeStatus::Failed(BodyDecodeError::Corrupt { detail, .. }) if detail.contains("zstd frames")),
        "{:?}",
        d.status
    );
    assert_eq!(d.bytes.len(), MAX_MEMBERS);

    // Floods end fast instead of grinding through every member.
    let empty_gz = gzip(b"");
    let empty_zst = zstd(b"");
    let skippable = [0x50u8, 0x2A, 0x4D, 0x18, 0, 0, 0, 0];
    for (coding, body) in [
        ("gzip", empty_gz.repeat(16 * MIB / empty_gz.len())),
        ("zstd", empty_zst.repeat(16 * MIB / empty_zst.len())),
        ("zstd", skippable.repeat(16 * MIB / skippable.len())),
    ] {
        let m = resp(&format!("Content-Encoding: {coding}\r\n"), &body);
        let t = crate::test_clock::Work::start();
        let d = decode(&m);
        let took = t.cpu();
        assert!(matches!(d.status, DecodeStatus::Failed(_)), "{coding}");
        assert!(
            took < Duration::from_secs(2),
            "{coding} flood took {took:?}"
        );
    }
}

#[test]
fn chunk_framing_floods_are_linear() {
    // 1-byte chunks and a 16 MiB extension line: linear, no quadratic scan.
    let mut ones = b"1\r\na\r\n".repeat(2 * MIB);
    ones.extend_from_slice(b"0\r\n\r\n");
    let mut ext = b"1;".to_vec();
    ext.resize(16 * MIB, b'a');
    ext.extend_from_slice(b"\r\na\r\n0\r\n\r\n");
    for body in [ones, ext] {
        let t = crate::test_clock::Work::start();
        let d = decode_parts(
            &body,
            Span::new(0, body.len()),
            true,
            &[],
            &DecodeLimits::default(),
        );
        let took = t.cpu();
        assert_eq!(d.status, DecodeStatus::Complete);
        assert!(took < Duration::from_secs(10), "took {took:?}");
    }
}

#[test]
fn zstd_checksum_mismatch_is_reported() {
    // QA R1: ruzstd leaves the content checksum to the caller.
    let data = b"checksummed ".repeat(50);
    let mut body = zstd(&data);
    let ok = decode(&resp("Content-Encoding: zstd\r\n", &body));
    assert_eq!(
        (ok.status, ok.bytes.as_slice()),
        (DecodeStatus::Complete, &data[..])
    );
    let n = body.len();
    body[n - 1] ^= 0xff;
    let d = decode(&resp("Content-Encoding: zstd\r\n", &body));
    assert!(
        matches!(
            &d.status,
            DecodeStatus::Failed(BodyDecodeError::Corrupt { step: DecodeStep::Zstd, detail })
                if detail.contains("checksum")
        ),
        "{:?}",
        d.status
    );
    assert_eq!(d.bytes, data);
}

#[test]
fn zstd_window_limit_is_8_mib() {
    // RFC 9659 §3: 8 MiB is accepted, anything larger refused (also for a
    // single-segment frame, whose window is its content size).
    let frame = |wd: u8| vec![0x28, 0xB5, 0x2F, 0xFD, 0x00, wd, 0x01, 0x00, 0x00];
    let ok = decode(&resp("Content-Encoding: zstd\r\n", &frame((23 - 10) << 3)));
    assert_eq!(ok.status, DecodeStatus::Complete);
    // 8 MiB + 1/8: exponent 23, mantissa 1.
    let big = decode(&resp(
        "Content-Encoding: zstd\r\n",
        &frame((23 - 10) << 3 | 1),
    ));
    assert!(
        matches!(big.status, DecodeStatus::Failed(_)),
        "{:?}",
        big.status
    );
    // Single segment, FCS (4 bytes) = 8 MiB + 1.
    let mut ss = vec![0x28, 0xB5, 0x2F, 0xFD, 0b1010_0000];
    ss.extend_from_slice(&(8 * 1024 * 1024u32 + 1).to_le_bytes());
    ss.extend_from_slice(&[0x01, 0x00, 0x00]);
    let d = decode(&resp("Content-Encoding: zstd\r\n", &ss));
    assert!(
        matches!(d.status, DecodeStatus::Failed(_)),
        "{:?}",
        d.status
    );
}

#[test]
fn zstd_huge_window_is_refused() {
    // Window descriptor for 2 GiB (exponent 21).
    let body = [0x28, 0xB5, 0x2F, 0xFD, 0x00, 21 << 3, 0x01, 0x00, 0x00];
    let d = decode(&resp("Content-Encoding: zstd\r\n", &body));
    assert!(
        matches!(d.status, DecodeStatus::Failed(_)),
        "{:?}",
        d.status
    );
}

#[test]
fn raw_bytes_are_untouched() {
    let body = chunk(&[&gzip(b"secret")]);
    let m = resp(
        "Transfer-Encoding: chunked\r\nContent-Encoding: gzip\r\n",
        &body,
    );
    let before = m.as_bytes().to_vec();
    let d = decode(&m);
    assert_eq!(d.bytes, b"secret");
    assert_eq!(m.as_bytes(), before.as_slice());
    assert_eq!(m.body(), body.as_slice());
}

// ---- caps and bombs --------------------------------------------------------

#[test]
fn plain_and_chunked_bodies_respect_the_cap() {
    let m = resp("", &[b'a'; 100]);
    let d = decode_body(&m, &limit(10));
    assert_eq!(d.bytes.len(), 10);
    assert_eq!(d.status, DecodeStatus::Truncated { limit: 10 });

    let m = resp("Transfer-Encoding: chunked\r\n", &chunk(&[&[b'a'; 100]]));
    let d = decode_body(&m, &limit(10));
    assert_eq!(d.bytes.len(), 10);
    assert_eq!(d.status, DecodeStatus::Truncated { limit: 10 });
}

#[test]
fn bombs_stop_at_a_small_cap() {
    let zeros = vec![0u8; 8 * MIB];
    for (coding, body) in [
        ("gzip", gzip(&zeros)),
        ("deflate", zlib(&zeros)),
        ("br", br(&zeros)),
        ("zstd", zstd_rle_bomb(64)),
    ] {
        let m = resp(&format!("Content-Encoding: {coding}\r\n"), &body);
        let d = decode_body(&m, &limit(MIB));
        assert_eq!(d.bytes.len(), MIB, "{coding}");
        assert_eq!(
            d.status,
            DecodeStatus::Truncated { limit: MIB as u64 },
            "{coding}"
        );
        assert_eq!(d.steps.len(), 1, "{coding}");
    }
}

/// 64 MiB of zeros as a "large window" Brotli stream (window 2^30), made
/// with libbrotlienc. About 14 bytes per 16 MiB metablock.
const BR_LARGE_WINDOW: [u8; 54] = [
    0x11, 0x1e, 0xff, 0xff, 0xff, 0x01, 0x90, 0x00, 0x88, 0xc7, 0x02, 0x21, 0xf7, 0xfe, 0x9f, 0xff,
    0xff, 0xff, 0x00, 0x48, 0x00, 0xc4, 0x61, 0x01, 0xa0, 0x7b, 0xff, 0xcf, 0xff, 0xff, 0x7f, 0x00,
    0x24, 0x00, 0xe2, 0xb0, 0x00, 0xd0, 0xbd, 0xff, 0xcf, 0xff, 0xff, 0x7f, 0x00, 0x12, 0x00, 0x71,
    0x58, 0x00, 0xe8, 0xde, 0xff, 0x03,
];

/// CRASHNET-1: `br` is RFC 7932, whose window ends at 16 MiB; browsers
/// refuse the large-window extension. A decoder that takes it grows its ring
/// buffer to the 1 GiB window before it hands out a first byte, so the output
/// cap comes too late and some 850 bytes of body cost 1 GiB of memory.
#[test]
fn br_large_window_is_refused() {
    let m = resp("Content-Encoding: br\r\n", &BR_LARGE_WINDOW);
    let d = decode_body(&m, &limit(1000));
    assert!(
        matches!(d.status, DecodeStatus::Failed(_)),
        "{:?} after {:?}",
        d.status,
        d.steps
    );
    assert!(d.steps.is_empty(), "{:?}", d.steps);
    assert_eq!(d.remaining, vec![ContentCoding::Brotli]);
}

/// The largest window RFC 7932 allows still decodes.
#[test]
fn br_16_mib_window_is_accepted() {
    let mut body = Vec::new();
    {
        let mut w = brotli::CompressorWriter::new(&mut body, 4096, 5, 24);
        w.write_all(b"hello hello hello")
            .unwrap_or_else(|e| panic!("{e}"));
    }
    let d = decode(&resp("Content-Encoding: br\r\n", &body));
    assert_eq!(d.status, DecodeStatus::Complete);
    assert_eq!(d.bytes, b"hello hello hello");
}

#[test]
fn nested_layers_each_have_the_cap() {
    // gzip(gzip(8 MiB zeros)): the inner stream is small, the outer output
    // large; each stage has its own cap, so the cut is at the cap itself.
    let zeros = vec![0u8; 8 * MIB];
    let inner = gzip(&zeros);
    let body = gzip(&inner);
    let m = resp("Content-Encoding: gzip, gzip\r\n", &body);
    let cap = MIB;
    let d = decode_body(&m, &limit(cap));
    assert_eq!(d.status, DecodeStatus::Truncated { limit: cap as u64 });
    assert_eq!(d.steps, vec![DecodeStep::Gzip, DecodeStep::Gzip]);
    assert_eq!(d.bytes.len(), cap);
    assert!(d.bytes.iter().all(|&b| b == 0));

    // The first layer alone fills the budget: stop there, report the rest.
    let m = resp("Content-Encoding: gzip, zstd\r\n", &zstd_rle_bomb(64));
    let d = decode_body(&m, &limit(MIB));
    assert_eq!(d.status, DecodeStatus::Truncated { limit: MIB as u64 });
    assert_eq!(d.steps, vec![DecodeStep::Zstd]);
    assert_eq!(d.remaining, vec![ContentCoding::Gzip]);
    assert_eq!(d.bytes.len(), MIB);
}

/// Playtest E6/E7 (QA): a chunked gzip body whose decoded size is under the
/// cap decodes whole, although de-chunked plus decoded bytes exceed it (the
/// earlier shared budget refused it and the view said "cut" wrongly).
#[test]
fn a_chunked_compressed_body_under_the_cap_decodes_whole() {
    let text: Vec<u8> = (0..3 * MIB).map(|i| b"abcdefgh"[i % 8]).collect();
    let mut noisy = text.clone();
    // Some entropy so the compressed stream is not tiny.
    for (i, b) in noisy.iter_mut().enumerate().step_by(7) {
        *b = (i % 251) as u8;
    }
    let packed = gzip(&noisy);
    let m = resp(
        "Content-Encoding: gzip\r\nTransfer-Encoding: chunked\r\n",
        &chunk(&[&packed]),
    );
    let cap = noisy.len() + 16;
    assert!(
        packed.len() + noisy.len() > cap,
        "the case needs the sum over the cap"
    );
    let d = decode_body(&m, &limit(cap));
    assert_eq!(d.status, DecodeStatus::Complete);
    assert_eq!(d.bytes, noisy);
    // The save of the decoded body is not refused either.
    let saved =
        crate::http::save::part_bytes(&m, crate::http::save::SavePart::BodyDecoded, &limit(cap))
            .unwrap();
    assert_eq!(saved.len(), noisy.len());
}

/// More stacked codings than are undone: stopped with a true reason.
#[test]
fn too_many_stacked_codings_stop_with_their_reason() {
    let mut body = b"hello".to_vec();
    for _ in 0..=MAX_CODING_LAYERS {
        body = gzip(&body);
    }
    let header = ["gzip"; MAX_CODING_LAYERS + 1].join(", ");
    let m = resp(&format!("Content-Encoding: {header}\r\n"), &body);
    let d = decode_body(&m, &limit(MIB));
    assert_eq!(
        d.status,
        DecodeStatus::Failed(BodyDecodeError::TooManyLayers {
            limit: MAX_CODING_LAYERS
        })
    );
    assert_eq!(d.steps.len(), MAX_CODING_LAYERS);
    assert_eq!(d.remaining, vec![ContentCoding::Gzip]);
}

#[test]
fn bombs_stop_at_the_default_cap_quickly() {
    // ~1 GiB of output each; must stop at 64 MiB in bounded time.
    let cap = DEFAULT_MAX_DECODED_LEN as usize;
    let zeros = vec![0u8; cap + MIB];
    let cases = [
        ("gzip", gzip(&zeros)),
        ("zstd", zstd_rle_bomb(8 * 1024)),
        ("br", br(&zeros)),
    ];
    drop(zeros);
    for (coding, body) in cases {
        let m = resp(&format!("Content-Encoding: {coding}\r\n"), &body);
        let t = Instant::now();
        let d = decode(&m);
        let took = t.elapsed();
        assert_eq!(d.bytes.len(), cap, "{coding}");
        assert!(
            matches!(d.status, DecodeStatus::Truncated { .. }),
            "{coding}"
        );
        assert!(
            took < Duration::from_secs(30),
            "{coding} bomb took {took:?}"
        );
    }
}

// ---- C3/B4 follow-up: tokens over chunk data, never over framing -----------

/// True if `s` lies inside one of `data` (no framing byte covered).
fn inside_data(s: Span, data: &[Span]) -> bool {
    data.iter().any(|d| d.encloses(s))
}

#[test]
fn chunked_json_is_tokenized_over_chunk_data() {
    let m = resp(
        "Content-Type: application/json\r\nTransfer-Encoding: chunked\r\n",
        &chunk(&[b"{\"ab", b"c\":12}"]),
    );
    let buf = m.as_bytes();
    let data = chunk_data_spans(buf, m.body_span()).unwrap_or_default();
    assert_eq!(data.len(), 2);
    let t = m.body_tokens();
    assert_eq!(t.status, TokenizeStatus::Tokenized);
    assert!(!t.tokens.is_empty());
    for tok in &t.tokens {
        assert!(inside_data(tok.span, &data), "{tok:?} covers framing");
    }
    assert!(t
        .tokens
        .windows(2)
        .all(|w| w[0].span.end <= w[1].span.start));
    // The key string straddles the boundary: two pieces of one kind.
    let key: Vec<_> = t
        .tokens
        .iter()
        .filter(|x| matches!(x.span.slice(buf), b"\"ab" | b"c\""))
        .collect();
    assert_eq!(key.len(), 2);
    assert_eq!(key[0].kind, key[1].kind);
    // Selections must be one raw span: the straddling key is dropped, the
    // number inside the second chunk is kept.
    for s in &t.selectable {
        assert!(inside_data(s.span, &data), "{s:?} covers framing");
        assert_ne!(s.span.slice(buf), b"abc");
    }
    assert!(t.selectable.iter().any(|s| s.span.slice(buf) == b"12"));
}

#[test]
fn chunked_markup_and_lenient_framing_are_tokenized() {
    // Sniffed HTML-ish with an LF-only framing (leniency): still tokenized.
    let m = resp(
        "Content-Type: text/html\r\nTransfer-Encoding: chunked\r\n",
        b"7\n<a>x</a\n1\n>\n0\n\n",
    );
    let t = m.body_tokens();
    assert_eq!(t.status, TokenizeStatus::Tokenized);
    let data = chunk_data_spans(m.as_bytes(), m.body_span()).unwrap_or_default();
    assert!(t.tokens.iter().all(|x| inside_data(x.span, &data)));
    assert_eq!(decode(&m).bytes, b"<a>x</a>");
}

#[test]
fn chunked_bodies_skip_when_framing_broken_or_kind_unsupported() {
    for (ct, body) in [
        ("application/json", b"zz\r\n{}\r\n0\r\n\r\n".to_vec()),
        ("application/json", b"2\r\n{}\r\n".to_vec()),
        ("application/json", b"2\r\n{}\r\r\n0\r\n\r\n".to_vec()),
        (
            "application/x-www-form-urlencoded",
            chunk(&[b"a=1&b", b"=2"]),
        ),
        (
            "multipart/form-data; boundary=x",
            chunk(&[b"--x\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\n1\r\n--x--\r\n"]),
        ),
    ] {
        let m = resp(
            &format!("Content-Type: {ct}\r\nTransfer-Encoding: chunked\r\n"),
            &body,
        );
        let t = m.body_tokens();
        assert_eq!(
            t.status,
            TokenizeStatus::Skipped(SkipReason::Chunked),
            "{ct} {body:?}"
        );
        assert!(t.tokens.is_empty() && t.selectable.is_empty());
    }
}

/// Per-body-byte highlighting kind of `m`, indexed by data offset; framing
/// bytes of a chunked body are left out via `data`.
fn kinds_by_data_offset(m: &HttpMessage, data: &[Span]) -> Vec<Option<crate::http::BodyTokenKind>> {
    let len: usize = data.iter().map(Span::len).sum();
    let mut out = vec![None; len];
    let mut base = 0;
    for d in data {
        for tok in &m.body_tokens().tokens {
            for x in tok.span.start.max(d.start)..tok.span.end.min(d.end) {
                out[base + x - d.start] = Some(tok.kind);
            }
        }
        base += d.len();
    }
    out
}

// ---- properties ------------------------------------------------------------

fn coding() -> impl Strategy<Value = ContentCoding> {
    prop_oneof![
        Just(ContentCoding::Gzip),
        Just(ContentCoding::Deflate),
        Just(ContentCoding::Brotli),
        Just(ContentCoding::Zstd),
        Just(ContentCoding::Compress),
        Just(ContentCoding::Other("x".into())),
    ]
}

proptest! {
    #[test]
    fn never_panics_and_respects_cap(
        body in proptest::collection::vec(any::<u8>(), 0..2048),
        chunked in any::<bool>(),
        codings in proptest::collection::vec(coding(), 0..4),
        cap in 0usize..4096,
        start in 0usize..64,
        extra in 0usize..64,
    ) {
        let span = Span::new(start, start + body.len() + extra);
        let d = decode_parts(&body, span, chunked, &codings, &limit(cap));
        prop_assert!(d.bytes.len() <= cap);
        prop_assert!(d.remaining.len() <= codings.len());
    }

    #[test]
    fn compressed_prefixes_never_panic(
        data in proptest::collection::vec(any::<u8>(), 0..512),
        cut in any::<prop::sample::Index>(),
        flip in any::<prop::sample::Index>(),
        c in coding(),
    ) {
        let mut enc = match c {
            ContentCoding::Gzip => gzip(&data),
            ContentCoding::Deflate => zlib(&data),
            ContentCoding::Brotli => br(&data),
            ContentCoding::Zstd => zstd(&data),
            _ => data.clone(),
        };
        if !enc.is_empty() {
            let i = flip.index(enc.len());
            enc[i] ^= 0x5a;
            enc.truncate(cut.index(enc.len() + 1));
        }
        let d = decode_parts(&enc, Span::new(0, enc.len()), false, &[c], &limit(4096));
        prop_assert!(d.bytes.len() <= 4096);
    }

    #[test]
    fn dechunk_round_trips(parts in proptest::collection::vec(
        proptest::collection::vec(any::<u8>(), 1..64), 0..8)
    ) {
        let refs: Vec<&[u8]> = parts.iter().map(Vec::as_slice).collect();
        let body = chunk(&refs);
        let d = dechunk(&body, Span::new(0, body.len()), usize::MAX);
        prop_assert_eq!(d.error, None);
        prop_assert_eq!(d.data, parts.concat());
        prop_assert_eq!(d.info.chunks, parts.len());
        prop_assert!(d.info.complete);
    }

    /// Splitting a body into chunks anywhere changes no highlighting kind of
    /// any data byte, and every kept selection is one the plain body has.
    #[test]
    fn chunked_tokens_match_plain_tokens(
        doc in prop::sample::select(vec![
            ("application/json", r#"{"key":"va\"lue","n":[1,2.5e3,true,null],"o":{"x":"y"}}"#),
            ("text/html", r#"<!DOCTYPE html><html><head><title>T</title></head><body class="a b"><p id=x>Hi &amp; bye</p><!-- c --><script>var a="<b>";</script></body></html>"#),
            ("application/xml", r#"<?xml version="1.0"?><r a='1'><![CDATA[x<y]]><c>t</c></r>"#),
        ]),
        cuts in proptest::collection::vec(any::<prop::sample::Index>(), 0..8),
        lf_only in any::<bool>(),
    ) {
        let (ct, doc) = doc;
        let doc = doc.as_bytes();
        let mut at: Vec<usize> = cuts.iter().map(|c| c.index(doc.len())).filter(|&c| c > 0).collect();
        at.sort_unstable();
        at.dedup();
        at.push(doc.len());
        let mut parts = Vec::new();
        let mut prev = 0;
        for &c in &at {
            parts.push(&doc[prev..c]);
            prev = c;
        }
        let mut body = chunk(&parts);
        if lf_only {
            body = String::from_utf8_lossy(&body).replace("\r\n", "\n").into_bytes();
            // Data CRLFs were none (the docs hold no CR/LF), so only framing changed.
        }
        let chunked = resp(&format!("Content-Type: {ct}\r\nTransfer-Encoding: chunked\r\n"), &body);
        let plain = resp(&format!("Content-Type: {ct}\r\nContent-Length: {}\r\n", doc.len()), doc);
        let data = chunk_data_spans(chunked.as_bytes(), chunked.body_span()).unwrap_or_default();
        prop_assert_eq!(chunked.body_tokens().status, TokenizeStatus::Tokenized);
        prop_assert_eq!(
            kinds_by_data_offset(&chunked, &data),
            kinds_by_data_offset(&plain, &[plain.body_span()])
        );
        let toks = &chunked.body_tokens().tokens;
        prop_assert!(toks.windows(2).all(|w| w[0].span.end <= w[1].span.start));
        let pb = plain.body_span().start;
        let mut base = 0;
        let mut mapped = Vec::new();
        for d in &data {
            for s in &chunked.body_tokens().selectable {
                if d.encloses(s.span) {
                    mapped.push((s.kind, base + s.span.start - d.start, base + s.span.end - d.start));
                }
            }
            base += d.len();
        }
        prop_assert_eq!(mapped.len(), chunked.body_tokens().selectable.len());
        for (k, s, e) in mapped {
            prop_assert!(
                plain.body_tokens().selectable.iter().any(|p| p.kind == k && p.span == Span::new(pb + s, pb + e)),
                "selection {:?} {}..{} not in the plain body", k, s, e
            );
        }
    }

    #[test]
    fn dechunk_never_panics(body in proptest::collection::vec(
        prop_oneof![Just(b'\r'), Just(b'\n'), Just(b'0'), Just(b'f'), Just(b';'), Just(b':'), any::<u8>()],
        0..256,
    ), cap in 0usize..300) {
        let d = dechunk(&body, Span::new(0, body.len()), cap);
        prop_assert!(d.data.len() <= cap);
        prop_assert!(d.data.len() <= body.len());
        // The span view agrees with the copying one.
        let full = dechunk(&body, Span::new(0, body.len()), usize::MAX);
        if let Some(spans) = chunk_data_spans(&body, Span::new(0, body.len())) {
            prop_assert!(full.error.is_none() && full.info.complete);
            prop_assert!(spans.windows(2).all(|w| w[0].end < w[1].start));
            prop_assert!(spans.iter().all(|s| !s.is_empty() && s.end <= body.len()));
            let joined: Vec<u8> = spans.iter().flat_map(|s| s.slice(&body).to_vec()).collect();
            prop_assert_eq!(joined, full.data);
        } else {
            prop_assert!(full.error.is_some() || !full.info.complete);
        }
    }

    /// Leniencies (bare LF anywhere, whitespace after sizes, no final
    /// empty line) never change the data, and are reported.
    #[test]
    fn lenient_framing_round_trips(
        parts in proptest::collection::vec(proptest::collection::vec(any::<u8>(), 1..32), 0..6),
        bare_lf in proptest::collection::vec(any::<bool>(), 16),
        size_ws in any::<bool>(),
        no_final in any::<bool>(),
    ) {
        let mut flags = bare_lf.iter().copied().cycle();
        let mut any_lf = false;
        let mut eol = |v: &mut Vec<u8>| {
            let lf = flags.next().unwrap_or(false);
            any_lf |= lf;
            v.extend_from_slice(if lf { b"\n" } else { b"\r\n" });
        };
        let mut body = Vec::new();
        for p in &parts {
            body.extend_from_slice(format!("{:x}", p.len()).as_bytes());
            if size_ws {
                body.push(b' ');
            }
            eol(&mut body);
            body.extend_from_slice(p);
            eol(&mut body);
        }
        body.push(b'0');
        eol(&mut body);
        if !no_final {
            eol(&mut body);
        }
        let d = dechunk(&body, Span::new(0, body.len()), usize::MAX);
        prop_assert_eq!(&d.error, &None);
        prop_assert!(d.info.complete);
        prop_assert_eq!(&d.data, &parts.concat());
        prop_assert_eq!(
            d.info.lenient.is_some(),
            any_lf || (size_ws && !parts.is_empty()) || no_final
        );
    }
}
