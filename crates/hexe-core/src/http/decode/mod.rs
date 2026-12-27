//! Decoded body view (checklist R1): de-chunk, then undo `Content-Encoding`.
//!
//! [`decode_body`] turns an [`HttpMessage`]'s body into the bytes the
//! application meant: chunk framing is removed first ([`chunked::dechunk`],
//! as lenient as the proxy's response reader and no more, leniencies
//! reported, trailers kept separately), then the content-codings are reversed
//! last-applied first — `gzip`/`x-gzip`, `deflate` (zlib-wrapped, raw
//! fallback), `br` and `zstd`. `identity` is a no-op; any other coding stops
//! decoding and is reported in [`DecodedBody::remaining`].
//!
//! The result is a derived view: the message's raw bytes stay authoritative
//! and are never touched. Every stage (the de-chunked data, then each
//! decoded layer) streams into a buffer bounded by **its own output cap**
//! ([`DecodeLimits`]), so "cut at the cap" means what it says: a 40 MiB
//! chunked gzip body under a 64 MiB cap decodes whole (playtest E6/E7 QA;
//! the earlier shared budget counted the de-chunked bytes too). Hitting the
//! cap yields a valid prefix and [`DecodeStatus::Truncated`]; a corrupt
//! stream yields whatever decoded before the error and
//! [`DecodeStatus::Failed`]. A layer that decodes nothing at all (e.g.
//! `Content-Encoding: gzip` over plain text) is not applied: its input is
//! returned with that coding left in `remaining`.
//!
//! Nested codings cannot multiply the work without bound: at most
//! [`MAX_CODING_LAYERS`] content-codings are undone (more is
//! [`BodyDecodeError::TooManyLayers`]), so the total output is at most
//! `(MAX_CODING_LAYERS + 1) × cap`. Peak memory is the raw message plus
//! twice the cap (one stage's input and output) plus decoder state
//! (≤ 16 MiB Brotli window, ≤ [`ZSTD_MAX_WINDOW`]).
//!
//! Work is linear in input plus capped output; gzip members and zstd frames
//! are limited to [`MAX_MEMBERS`] so floods of empty ones cannot burn CPU.
//! Decompressing up to the cap (64 MiB by default) still takes real CPU
//! time: **callers must run this off the UI thread** (e.g.
//! `tokio::task::spawn_blocking`). Nothing here does I/O, blocks on locks,
//! or panics on hostile input.

pub mod chunked;
mod view;

use std::borrow::Cow;
use std::fmt;
use std::io::{self, Read};

use flate2::bufread::GzDecoder;
use flate2::read::{DeflateDecoder, ZlibDecoder};
use ruzstd::decoding::{FrameDecoder, StreamingDecoder};

use super::body::ContentCoding;
use super::message::HttpMessage;
use super::span::Span;
use crate::transmuter::MAX_DECOMPRESSED_LEN;

pub use view::{decoded_view, DecodedView, DEFAULT_VIEW_LIMIT};

pub use chunked::{
    chunk_data_spans, dechunk, ChunkedError, ChunkedInfo, Dechunked, Leniency, LeniencyKind,
    Trailer,
};

/// Default output cap for each stage of one decoded body (same as the Transmuter's
/// [`MAX_DECOMPRESSED_LEN`], 64 MiB).
pub const DEFAULT_MAX_DECODED_LEN: u64 = MAX_DECOMPRESSED_LEN;

/// Largest zstd window accepted (8 MiB, RFC 9659 §3; browsers enforce the
/// same). Bounds the decoder's allocation independently of the output cap.
pub const ZSTD_MAX_WINDOW: u64 = 8 * 1024 * 1024;

/// Most gzip members or zstd frames (skippable ones included) one body may
/// hold. Servers send one, a few when concatenating; each extra member costs
/// a decoder reset (microseconds), so a body of thousands of empty members
/// would burn seconds of CPU without producing output (QA R1).
pub const MAX_MEMBERS: usize = 1024;

/// Most content-codings one body may stack and still be decoded (real
/// servers send one, rarely two; each layer may produce up to the cap).
pub const MAX_CODING_LAYERS: usize = 4;

/// Read buffer for streaming decoders.
const READ_CHUNK: usize = 64 * 1024;

/// Bounds for [`decode_body`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DecodeLimits {
    /// Bytes each stage (the de-chunked data, each decoded layer) may
    /// produce. Output beyond it is cut and the status is `Truncated`.
    pub max_output: u64,
}

impl Default for DecodeLimits {
    fn default() -> Self {
        Self {
            max_output: DEFAULT_MAX_DECODED_LEN,
        }
    }
}

/// One decoding layer that was applied (fully or, on error/cap, partially).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DecodeStep {
    /// `Transfer-Encoding: chunked` framing removed.
    Dechunk,
    /// `gzip` / `x-gzip` (concatenated members included).
    Gzip,
    /// `deflate`.
    Deflate {
        /// True for a zlib-wrapped stream (RFC 9110), false for raw deflate
        /// (what some servers send instead).
        zlib: bool,
    },
    /// `br`.
    Brotli,
    /// `zstd` (concatenated and skippable frames included).
    Zstd,
}

impl fmt::Display for DecodeStep {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Dechunk => "chunked",
            Self::Gzip => "gzip",
            Self::Deflate { zlib: true } => "deflate",
            Self::Deflate { zlib: false } => "deflate (raw)",
            Self::Brotli => "br",
            Self::Zstd => "zstd",
        })
    }
}

/// Why decoding a body failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BodyDecodeError {
    /// The chunk framing is malformed.
    #[error("chunked framing: {0}")]
    Chunked(#[from] ChunkedError),
    /// A compressed stream is corrupt, truncated or has trailing junk.
    #[error("{step} stream is corrupt or truncated: {detail}")]
    Corrupt {
        /// The layer that failed.
        step: DecodeStep,
        /// The decoder's message.
        detail: String,
    },
    /// More content-codings are stacked than are undone.
    #[error("more than {limit} content-codings are stacked")]
    TooManyLayers {
        /// [`MAX_CODING_LAYERS`].
        limit: usize,
    },
}

/// Overall outcome of [`decode_body`]; the first problem met wins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeStatus {
    /// Every layer was removed completely.
    Complete,
    /// The output budget was hit; the bytes are a prefix of the full body.
    Truncated {
        /// The budget, in bytes.
        limit: u64,
    },
    /// A coding this build cannot undo (`compress`, unknown names); the
    /// bytes are still encoded with [`DecodedBody::remaining`].
    Unsupported(ContentCoding),
    /// Framing or a stream was malformed; the bytes are what decoded before
    /// the error (or the failing layer's input if nothing did).
    Failed(BodyDecodeError),
}

/// The decoded view of a message body. See the [module docs](self).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedBody {
    /// The decoded bytes (at most [`DecodeLimits::max_output`]).
    pub bytes: Vec<u8>,
    /// Layers applied, in application order (de-chunking first).
    pub steps: Vec<DecodeStep>,
    /// Content-codings still on `bytes`, in header order (empty unless
    /// decoding stopped early).
    pub remaining: Vec<ContentCoding>,
    /// Whether decoding completed.
    pub status: DecodeStatus,
    /// Chunk framing details when the body was chunked and de-chunked.
    pub chunked: Option<ChunkedInfo>,
}

impl DecodedBody {
    /// True if every layer was removed and nothing was cut.
    pub fn is_complete(&self) -> bool {
        self.status == DecodeStatus::Complete
    }

    /// True if no layer was applied (`bytes` equals the raw body, up to the
    /// cap).
    pub fn is_identity(&self) -> bool {
        self.steps.is_empty()
    }
}

/// Decodes `msg`'s body using the codings its headers declare
/// ([`HttpMessage::body_detection`]). Never mutates `msg`. CPU-heavy for
/// large bodies: run off the UI thread.
pub fn decode_body(msg: &HttpMessage, limits: &DecodeLimits) -> DecodedBody {
    let d = msg.body_detection();
    decode_parts(
        msg.as_bytes(),
        msg.body_span(),
        d.chunked,
        &d.content_encoding,
        limits,
    )
}

/// Decodes the body `body` of `buf`: de-chunks when `chunked`, then reverses
/// `codings` (header order, i.e. first-applied first). The building block of
/// [`decode_body`] for callers that hold bytes rather than a message.
pub fn decode_parts(
    buf: &[u8],
    body: Span,
    chunked: bool,
    codings: &[ContentCoding],
    limits: &DecodeLimits,
) -> DecodedBody {
    let cap = usize::try_from(limits.max_output).unwrap_or(usize::MAX);
    let raw = body.get(buf).unwrap_or_else(|| {
        let end = body.end.min(buf.len());
        buf.get(body.start.min(end)..end).unwrap_or_default()
    });
    let mut out = DecodedBody {
        bytes: Vec::new(),
        steps: Vec::new(),
        remaining: codings.to_vec(),
        status: DecodeStatus::Complete,
        chunked: None,
    };
    let truncated = DecodeStatus::Truncated {
        limit: limits.max_output,
    };
    let mut cur: Cow<'_, [u8]> = Cow::Borrowed(raw);
    let mut layers = 0usize;

    if chunked {
        let dc = dechunk(buf, body, cap);
        if dc.truncated {
            out.status = truncated.clone();
        } else if let Some(e) = dc.error {
            out.status = DecodeStatus::Failed(e.into());
        }
        if dc.data.is_empty() && !out.is_complete() && !raw.is_empty() {
            // Framing broken before any data: show the body as it is.
            out.bytes = raw.get(..cap.min(raw.len())).unwrap_or_default().to_vec();
            return out;
        }
        out.steps.push(DecodeStep::Dechunk);
        out.chunked = Some(dc.info);
        cur = Cow::Owned(dc.data);
    }

    while let Some(coding) = out.remaining.last().cloned() {
        if cur.is_empty() {
            // Nothing to decode (HEAD, 304, empty body): nothing is encoded.
            if out.is_complete() {
                out.remaining.clear();
            }
            break;
        }
        if layers == MAX_CODING_LAYERS {
            if out.is_complete() {
                out.status = DecodeStatus::Failed(BodyDecodeError::TooManyLayers {
                    limit: MAX_CODING_LAYERS,
                });
            }
            break;
        }
        layers += 1;
        let Some((step, decoded, outcome)) = run_layer(&coding, &cur, cap) else {
            if out.is_complete() {
                out.status = DecodeStatus::Unsupported(coding);
            }
            break;
        };
        let done = outcome == Outcome::Done;
        match outcome {
            Outcome::Done => {}
            Outcome::CapHit => {
                if out.is_complete() {
                    out.status = truncated.clone();
                }
            }
            Outcome::Error(detail) => {
                // After a cut or a framing error the layer saw a prefix, so
                // its own error is a consequence: keep the first problem.
                if out.is_complete() {
                    out.status = DecodeStatus::Failed(BodyDecodeError::Corrupt { step, detail });
                }
            }
        }
        if decoded.is_empty() && !done {
            break;
        }
        out.steps.push(step);
        out.remaining.pop();
        cur = Cow::Owned(decoded);
    }

    out.bytes = match cur {
        Cow::Owned(v) => v,
        Cow::Borrowed(b) => {
            // No layer applied: copy the raw body, honouring the cap.
            if b.len() > cap && out.is_complete() {
                out.status = truncated;
            }
            b.get(..cap.min(b.len())).unwrap_or_default().to_vec()
        }
    };
    out
}

/// How one capped layer ended.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Outcome {
    /// The stream ended cleanly within the budget.
    Done,
    /// The budget was reached; output is a prefix.
    CapHit,
    /// The decoder reported an error; output is what came before it.
    Error(String),
}

/// Runs the decoder for `coding` over `input`; `None` if unsupported.
fn run_layer(
    coding: &ContentCoding,
    input: &[u8],
    budget: usize,
) -> Option<(DecodeStep, Vec<u8>, Outcome)> {
    Some(match coding {
        ContentCoding::Gzip => {
            let (v, o) = read_capped(GzMembers::new(input), budget);
            (DecodeStep::Gzip, v, o)
        }
        ContentCoding::Deflate => {
            let zlib = looks_like_zlib(input);
            let (v, o) = if zlib {
                read_capped(ZlibDecoder::new(input), budget)
            } else {
                read_capped(DeflateDecoder::new(input), budget)
            };
            (DecodeStep::Deflate { zlib }, v, o)
        }
        ContentCoding::Brotli => {
            let mut decoder = brotli_decompressor::Decompressor::new(input, READ_CHUNK);
            // The crate turns "large window" streams on by default. `br`
            // (RFC 7932) has none, and one can ask for a 1 GiB window.
            decoder.set_parameter(
                brotli_decompressor::BrotliDecoderParameter::BROTLI_DECODER_PARAM_LARGE_WINDOW,
                0,
            );
            let (v, o) = read_capped(decoder, budget);
            (DecodeStep::Brotli, v, o)
        }
        ContentCoding::Zstd => {
            let (v, o) = read_capped(ZstdFrames::new(input), budget);
            (DecodeStep::Zstd, v, o)
        }
        ContentCoding::Compress | ContentCoding::Other(_) => return None,
    })
}

/// True if `input` starts with a valid zlib header (CM = 8, window ≤ 32 KiB,
/// FCHECK ok) — the same test browsers use to pick zlib over raw deflate.
fn looks_like_zlib(input: &[u8]) -> bool {
    match input {
        [cmf, flg, ..] => {
            cmf & 0x0f == 8 && cmf >> 4 <= 7 && (u16::from(*cmf) << 8 | u16::from(*flg)) % 31 == 0
        }
        _ => false,
    }
}

/// Reads `r` to the end into a buffer of at most `budget` bytes. Never
/// allocates beyond the budget, whatever the stream claims.
fn read_capped(mut r: impl Read, budget: usize) -> (Vec<u8>, Outcome) {
    let mut out = Vec::new();
    let mut buf = vec![0u8; READ_CHUNK];
    loop {
        let n = match r.read(&mut buf) {
            Ok(0) => return (out, Outcome::Done),
            Ok(n) => n.min(buf.len()),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return (out, Outcome::Error(e.to_string())),
        };
        let room = budget.saturating_sub(out.len());
        let take = n.min(room);
        if out.capacity() - out.len() < take {
            let want = out
                .capacity()
                .saturating_mul(2)
                .max(out.len() + take)
                .min(budget);
            out.reserve_exact(want.saturating_sub(out.len()));
        }
        out.extend_from_slice(buf.get(..take).unwrap_or_default());
        if n > room {
            return (out, Outcome::CapHit);
        }
    }
}

/// The error for a body with more than [`MAX_MEMBERS`] members/frames.
fn too_many(what: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("more than {MAX_MEMBERS} {what}"),
    )
}

/// Streams every member of a gzip body (RFC 1952 §2.2), at most
/// [`MAX_MEMBERS`]; anything after a member must be another member.
struct GzMembers<'a> {
    rest: &'a [u8],
    cur: Option<GzDecoder<&'a [u8]>>,
    members: usize,
}

impl<'a> GzMembers<'a> {
    fn new(input: &'a [u8]) -> Self {
        Self {
            rest: input,
            cur: None,
            members: 0,
        }
    }
}

impl Read for GzMembers<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            if let Some(dec) = self.cur.as_mut() {
                let n = dec.read(buf)?;
                if n > 0 {
                    return Ok(n);
                }
                // Member done (trailer checked): continue after it.
                if let Some(dec) = self.cur.take() {
                    self.rest = dec.into_inner();
                }
            }
            if self.rest.is_empty() {
                return Ok(0);
            }
            self.members += 1;
            if self.members > MAX_MEMBERS {
                return Err(too_many("gzip members"));
            }
            self.cur = Some(GzDecoder::new(self.rest));
        }
    }
}

/// Streams every frame of a zstd body: data frames back to back, skippable
/// frames skipped. ruzstd's [`StreamingDecoder`] handles one frame at a time;
/// its [`FrameDecoder`] is reused across frames.
struct ZstdFrames<'a> {
    rest: &'a [u8],
    cur: Option<StreamingDecoder<&'a [u8], FrameDecoder>>,
    spare: Option<FrameDecoder>,
    frames: usize,
}

impl<'a> ZstdFrames<'a> {
    fn new(input: &'a [u8]) -> Self {
        Self {
            rest: input,
            cur: None,
            spare: None,
            frames: 0,
        }
    }
}

impl Read for ZstdFrames<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            if let Some(dec) = self.cur.as_mut() {
                let n = dec.read(buf)?;
                if n > 0 {
                    return Ok(n);
                }
                if let Some(dec) = self.cur.take() {
                    let (rest, frame) = dec.into_parts();
                    // ruzstd reads the frame checksum but leaves checking
                    // it to the caller (libzstd, i.e. browsers, check it).
                    if let (Some(want), Some(got)) = (
                        frame.get_checksum_from_data(),
                        frame.get_calculated_checksum(),
                    ) {
                        if want != got {
                            return Err(io::Error::new(
                                io::ErrorKind::InvalidData,
                                "content checksum mismatch",
                            ));
                        }
                    }
                    self.rest = rest;
                    self.spare = Some(frame);
                }
            }
            if self.rest.is_empty() {
                return Ok(0);
            }
            self.frames += 1;
            if self.frames > MAX_MEMBERS {
                return Err(too_many("zstd frames"));
            }
            match self.rest {
                [] => return Ok(0),
                [a, b, c, d, ..]
                    if u32::from_le_bytes([*a, *b, *c, *d]) & 0xFFFF_FFF0 == 0x184D_2A50 =>
                {
                    // Skippable frame: magic, u32 LE length, payload.
                    let len = match self.rest.get(4..8) {
                        Some(&[a, b, c, d]) => u32::from_le_bytes([a, b, c, d]),
                        _ => return Err(io::ErrorKind::UnexpectedEof.into()),
                    };
                    let skip = usize::try_from(len).unwrap_or(usize::MAX).saturating_add(8);
                    self.rest = self
                        .rest
                        .get(skip..)
                        .ok_or(io::Error::from(io::ErrorKind::UnexpectedEof))?;
                }
                _ => {
                    let frame = self.spare.take().unwrap_or_else(|| {
                        let mut f = FrameDecoder::new();
                        f.set_max_window_size(ZSTD_MAX_WINDOW);
                        f
                    });
                    let dec = StreamingDecoder::new_with_decoder(self.rest, frame)
                        .map_err(io::Error::other)?;
                    self.cur = Some(dec);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
