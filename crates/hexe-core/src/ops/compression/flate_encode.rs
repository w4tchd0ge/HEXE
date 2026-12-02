//! `gzip-encode`, `zlib-encode`, `deflate-encode`: DEFLATE (RFC 1951)
//! compression with `flate2`, wrapped as gzip (RFC 1952), zlib (RFC 1950)
//! or left raw.
//!
//! The gzip member header is written here, from the arguments only: the
//! modification time is an argument (default 0, never the clock), the file
//! name and comment are written only when given, XFL is 0 and OS is 255
//! ("unknown"), as CyberChef writes them. The body is `flate2`'s, so its
//! bytes differ from CyberChef's (zlib.js) for the same input; both are
//! valid DEFLATE and decode to the same bytes.

use std::io::Write;

use flate2::write::{DeflateEncoder, ZlibEncoder};
use serde_json::Value;

use super::stream::{
    compress_failed, encoder_cost, feed, flate_level, CappedWriter, DEFLATE_STATE, LEVEL,
};
use crate::ops::{
    ArgKind, ArgSpec, Args, ArgsError, Cost, OpCx, OpError, OpGroup, OpSpec, Operation,
};

/// Longest gzip file name, in bytes.
const MAX_NAME: usize = 1024;
/// Longest gzip comment, in bytes.
const MAX_COMMENT: usize = 4096;

/// FLG bits of the gzip header (RFC 1952 §2.3.1).
const FHCRC: u8 = 0x02;
const FNAME: u8 = 0x08;
const FCOMMENT: u8 = 0x10;

const GZIP_ARGS: &[ArgSpec] = &[
    LEVEL,
    ArgSpec {
        key: "filename",
        label: "File name",
        help: "Stored in the header when given (ISO 8859-1, no NUL)",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Text {
            max: MAX_NAME,
            default: "",
        },
    },
    ArgSpec {
        key: "comment",
        label: "Comment",
        help: "Stored in the header when given (ISO 8859-1, no NUL)",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Text {
            max: MAX_COMMENT,
            default: "",
        },
    },
    ArgSpec {
        key: "header_crc",
        label: "Header checksum",
        help: "Add the header CRC-16 (FHCRC); CyberChef's file checksum",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bool { default: false },
    },
    ArgSpec {
        key: "mtime",
        label: "Modification time",
        help: "Unix seconds stored in the header; 0 means none",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Int {
            min: 0,
            max: u32::MAX as i64,
            default: 0,
        },
    },
];

/// Registry entry for gzip.
pub(super) const GZIP: OpSpec = OpSpec {
    id: "gzip-encode",
    title: "Gzip compress",
    group: OpGroup::Compression,
    help: "Compress to a gzip member (RFC 1952)",
    description: "Compresses the input with DEFLATE into one gzip member (RFC 1952). \
                  The header holds the modification time given (0 by default: the clock \
                  is never read), XFL 0 and OS 255 (unknown), and a file name, a comment \
                  and a header CRC-16 only when asked for; name and comment are ISO \
                  8859-1, so a character above U+00FF or a NUL is refused. Any bytes are \
                  accepted. The compressed body is flate2's: valid and deterministic, but \
                  not byte-identical to CyberChef's, and CyberChef's fixed-Huffman type \
                  is not available.",
    names: &["Gzip"],
    keywords: &["compression", "compress", "deflate", "gz"],
    args: GZIP_ARGS,
    build: build_gzip,
    summary: None,
};

/// Registry entry for zlib.
pub(super) const ZLIB: OpSpec = OpSpec {
    id: "zlib-encode",
    title: "Zlib deflate",
    group: OpGroup::Compression,
    help: "Compress to a zlib stream (RFC 1950)",
    description: "Compresses the input with DEFLATE inside a zlib wrapper (RFC 1950): \
                  the two-byte header (78 9C, or 78 01 for stored blocks), the data and \
                  its Adler-32. Any bytes are accepted. The body is flate2's, not \
                  byte-identical to CyberChef's; the fixed-Huffman type is not available.",
    names: &["Zlib Deflate"],
    keywords: &["compression", "compress", "deflate", "zlib"],
    args: &[LEVEL],
    build: |a| build_plain(a, Wrap::Zlib),
    summary: None,
};

/// Registry entry for raw deflate.
pub(super) const DEFLATE: OpSpec = OpSpec {
    id: "deflate-encode",
    title: "Raw deflate",
    group: OpGroup::Compression,
    help: "Compress to raw DEFLATE data (RFC 1951)",
    description: "Compresses the input to a raw DEFLATE stream (RFC 1951), with no \
                  header or checksum. Any bytes are accepted. The output is flate2's, \
                  not byte-identical to CyberChef's; the fixed-Huffman type is not \
                  available.",
    names: &["Raw Deflate"],
    keywords: &["compression", "compress", "deflate", "raw"],
    args: &[LEVEL],
    build: |a| build_plain(a, Wrap::Raw),
    summary: None,
};

/// The container around the DEFLATE data.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Wrap {
    /// A gzip member with this header.
    Gzip(Vec<u8>),
    /// A zlib stream.
    Zlib,
    /// Raw DEFLATE.
    Raw,
}

/// A built DEFLATE compressor.
#[derive(Debug)]
struct FlateEncode {
    wrap: Wrap,
    level: flate2::Compression,
}

fn build_plain(raw: &Value, wrap: Wrap) -> Result<Box<dyn Operation>, ArgsError> {
    let args = Args::parse(&[LEVEL], raw)?;
    Ok(Box::new(FlateEncode {
        wrap,
        level: flate_level(args.choice("level")),
    }))
}

fn build_gzip(raw: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = Args::parse(GZIP_ARGS, raw)?;
    let name = latin1("filename", args.text("filename"))?;
    let comment = latin1("comment", args.text("comment"))?;
    let mtime = u32::try_from(args.int("mtime")).map_err(|_| ArgsError::Invalid {
        key: "mtime".into(),
        reason: "must be 0 to 4294967295".into(),
    })?;
    Ok(Box::new(FlateEncode {
        wrap: Wrap::Gzip(gzip_header(&name, &comment, args.flag("header_crc"), mtime)),
        level: flate_level(args.choice("level")),
    }))
}

/// `text` as ISO 8859-1 bytes for a gzip header field: a character above
/// U+00FF or a NUL (the field terminator) is refused.
fn latin1(key: &str, text: &str) -> Result<Vec<u8>, ArgsError> {
    text.chars()
        .map(|c| match u8::try_from(u32::from(c)) {
            Ok(0) => Err("a NUL ends the field: leave it out"),
            Ok(b) => Ok(b),
            Err(_) => Err("gzip stores ISO 8859-1: no character above U+00FF"),
        })
        .collect::<Result<Vec<u8>, _>>()
        .map_err(|reason| ArgsError::Invalid {
            key: key.to_owned(),
            reason: reason.to_owned(),
        })
}

/// The gzip member header (RFC 1952 §2.3): magic, CM 8 (deflate), the flags,
/// MTIME, XFL 0, OS 255; then the zero-terminated name and comment when
/// present, then the CRC-16 of all of that when asked for.
fn gzip_header(name: &[u8], comment: &[u8], header_crc: bool, mtime: u32) -> Vec<u8> {
    let mut flags = 0;
    if !name.is_empty() {
        flags |= FNAME;
    }
    if !comment.is_empty() {
        flags |= FCOMMENT;
    }
    if header_crc {
        flags |= FHCRC;
    }
    let mut h = vec![0x1f, 0x8b, 8, flags];
    h.extend_from_slice(&mtime.to_le_bytes());
    h.extend_from_slice(&[0, 0xff]);
    for field in [name, comment] {
        if !field.is_empty() {
            h.extend_from_slice(field);
            h.push(0);
        }
    }
    if header_crc {
        // RFC 1952 §2.3.1: the two least significant bytes of the CRC-32 of
        // the header up to here.
        let crc = crc32fast::hash(&h).to_le_bytes();
        h.extend_from_slice(crc.get(..2).unwrap_or_default());
    }
    h
}

impl FlateEncode {
    /// Compresses into `sink`.
    fn write(&self, sink: &mut CappedWriter, input: &[u8], cx: &OpCx<'_>) -> Result<(), OpError> {
        match &self.wrap {
            Wrap::Gzip(header) => {
                sink.write_all(header).map_err(|e| compress_failed(&e))?;
                let mut enc = DeflateEncoder::new(&mut *sink, self.level);
                feed(&mut enc, input, cx)?;
                enc.finish().map_err(|e| compress_failed(&e))?;
                // RFC 1952 §2.3.1: CRC-32 and ISIZE (the length mod 2^32).
                // The truncating cast is that modulus.
                let isize = input.len() as u32;
                sink.write_all(&crc32fast::hash(input).to_le_bytes())
                    .and_then(|()| sink.write_all(&isize.to_le_bytes()))
                    .map_err(|e| compress_failed(&e))
            }
            Wrap::Zlib => {
                let mut enc = ZlibEncoder::new(&mut *sink, self.level);
                feed(&mut enc, input, cx)?;
                enc.finish().map(drop).map_err(|e| compress_failed(&e))
            }
            Wrap::Raw => {
                let mut enc = DeflateEncoder::new(&mut *sink, self.level);
                feed(&mut enc, input, cx)?;
                enc.finish().map(drop).map_err(|e| compress_failed(&e))
            }
        }
    }
}

impl Operation for FlateEncode {
    fn id(&self) -> &str {
        match self.wrap {
            Wrap::Gzip(_) => GZIP.id,
            Wrap::Zlib => ZLIB.id,
            Wrap::Raw => DEFLATE.id,
        }
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let mut sink = CappedWriter::new(cx.limit, input.len() / 2 + 64);
        let result = self.write(&mut sink, input, cx);
        sink.finish(result)
    }

    fn cost(&self, input_len: usize) -> Cost {
        // LZ77 matching and Huffman coding: a few passes over the input.
        encoder_cost(input_len, 4, DEFLATE_STATE)
    }
}
