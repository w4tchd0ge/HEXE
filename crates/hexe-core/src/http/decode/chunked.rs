//! `Transfer-Encoding: chunked` parser (RFC 9112 §7.1) for the decoded view.
//!
//! Works on a body [`Span`] of the raw message buffer so every error and
//! trailer field carries an absolute offset. This is a **view** of a message
//! whose end was already decided (by the proxy's framing, or by the user in
//! Recast); it never frames live traffic. Its rules therefore mirror the
//! proxy's lenient *response* reader ([`crate::net::h1::BodyReader::new`]) for
//! the leniencies real servers produce, so the view agrees with how hexe
//! itself delimited the message, and the first leniency relied on is reported
//! in [`ChunkedInfo::lenient`] so the UI can flag it (the proxy refuses these
//! on client requests, where they are a smuggling vector):
//!
//! * a bare LF ends a chunk-size line, the data's CRLF, or a trailer line
//!   ([`LeniencyKind::BareLf`]);
//! * whitespace after the size with no extension
//!   ([`LeniencyKind::SizeWhitespace`]);
//! * the body ends right after the last chunk or a complete trailer line,
//!   without the final empty line ([`LeniencyKind::MissingFinalCrlf`]) — all
//!   data is known by then, so nothing is ambiguous.
//!
//! Everything else stays strict: chunk sizes are `1*HEXDIG` (no sign, no
//! `0x`, no leading whitespace) and overflow is an error, not a wrap; junk
//! after the size that is not a `;` extension is an error; a bare CR is an
//! error (some parsers end lines on it, others do not — the view refuses to
//! pick a side). The declared size never drives an allocation: data is
//! copied only as far as the input actually reaches, and only up to the
//! output cap. Work is linear in the body length.

use super::super::span::Span;

/// Malformed chunk framing; `offset` is absolute in the message buffer.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ChunkedError {
    /// A chunk-size line does not start with a hex digit, or has junk after
    /// the digits that is not a `;` extension.
    #[error("invalid chunk size at byte {offset}")]
    InvalidChunkSize {
        /// Offset of the offending byte.
        offset: usize,
    },
    /// The chunk size does not fit in 64 bits / the address space.
    #[error("chunk size overflows at byte {offset}")]
    ChunkSizeOverflow {
        /// Offset of the chunk-size line.
        offset: usize,
    },
    /// A line contains a CR not followed by LF.
    #[error("bare CR at byte {offset} (CRLF required)")]
    BareLineEnding {
        /// Offset of the lone CR.
        offset: usize,
    },
    /// Chunk data is not followed by a line break.
    #[error("chunk data not followed by CRLF at byte {offset}")]
    MissingDataCrlf {
        /// Offset just past the chunk data.
        offset: usize,
    },
    /// A trailer line is not a `name: value` field.
    #[error("invalid trailer field at byte {offset}")]
    InvalidTrailer {
        /// Offset of the trailer line.
        offset: usize,
    },
    /// The body ended before the last chunk.
    #[error("chunked body ends early at byte {offset}")]
    UnexpectedEof {
        /// Offset where more input was expected (the body end).
        offset: usize,
    },
}

/// A deviation from RFC 9112 framing that the parser accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LeniencyKind {
    /// A line ended in a bare LF instead of CRLF.
    BareLf,
    /// Whitespace followed the chunk size without a `;` extension.
    SizeWhitespace,
    /// The body ended after the last chunk (or a complete trailer line)
    /// without the terminating empty line.
    MissingFinalCrlf,
}

/// The first leniency met, with its absolute offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Leniency {
    /// What was tolerated.
    pub kind: LeniencyKind,
    /// Offset of the offending byte (or the body end).
    pub offset: usize,
}

/// One trailer field (`name: value`), spans into the message buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Trailer {
    /// The field name.
    pub name: Span,
    /// The field value, surrounding whitespace excluded.
    pub value: Span,
}

/// What the chunk framing contained besides the data.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChunkedInfo {
    /// Number of data chunks parsed (the last, zero-size chunk excluded).
    pub chunks: usize,
    /// Trailer fields after the last chunk, in order.
    pub trailers: Vec<Trailer>,
    /// Bytes after the terminating CRLF (pipelined data or junk); empty
    /// when there are none or framing did not complete.
    pub excess: Span,
    /// True if the last chunk and the trailer section were parsed.
    pub complete: bool,
    /// The first leniency the parse relied on (`None` for RFC-exact
    /// framing). See the [module docs](self).
    pub lenient: Option<Leniency>,
}

/// Result of [`dechunk`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dechunked {
    /// The concatenated chunk data (at most the cap; a prefix on error).
    pub data: Vec<u8>,
    /// Framing details.
    pub info: ChunkedInfo,
    /// True if the data was cut at the cap (framing was still validated).
    pub truncated: bool,
    /// The first framing error, if any.
    pub error: Option<ChunkedError>,
}

/// De-chunks the body `body` of `buf`, copying at most `cap` data bytes.
/// Never panics; offsets beyond `buf` are clamped.
pub fn dechunk(buf: &[u8], body: Span, cap: usize) -> Dechunked {
    parse(buf, body, cap, None)
}

/// The spans of every chunk's data in `buf`, in order, if the framing of
/// `body` is complete and error-free (leniencies allowed). Copies no data.
/// Lets callers work on chunk data while keeping offsets into the raw buffer
/// (e.g. tokenizing a chunked body, rule 2).
pub fn chunk_data_spans(buf: &[u8], body: Span) -> Option<Vec<Span>> {
    let mut spans = Vec::new();
    let d = parse(buf, body, 0, Some(&mut spans));
    (d.error.is_none() && d.info.complete).then_some(spans)
}

fn parse(buf: &[u8], body: Span, cap: usize, spans: Option<&mut Vec<Span>>) -> Dechunked {
    let end = body.end.min(buf.len());
    let mut p = Parser {
        buf,
        end,
        out: Dechunked {
            data: Vec::new(),
            info: ChunkedInfo {
                excess: Span::empty(end),
                ..ChunkedInfo::default()
            },
            truncated: false,
            error: None,
        },
        cap,
        spans,
    };
    if let Err(e) = p.run(body.start.min(end)) {
        p.out.error = Some(e);
    }
    p.out
}

struct Parser<'a, 's> {
    buf: &'a [u8],
    end: usize,
    out: Dechunked,
    cap: usize,
    /// Collects chunk-data spans when set ([`chunk_data_spans`]).
    spans: Option<&'s mut Vec<Span>>,
}

impl Parser<'_, '_> {
    fn run(&mut self, mut pos: usize) -> Result<(), ChunkedError> {
        loop {
            let (line_end, next) = self.line(pos)?;
            let (size, ws) = chunk_size(self.buf, pos, line_end)?;
            if let Some(at) = ws {
                self.lenient(LeniencyKind::SizeWhitespace, at);
            }
            pos = next;
            if size == 0 {
                break;
            }
            let data_end = pos
                .checked_add(size)
                .ok_or(ChunkedError::ChunkSizeOverflow { offset: pos })?;
            self.copy(pos, data_end.min(self.end));
            if data_end > self.end {
                return Err(ChunkedError::UnexpectedEof { offset: self.end });
            }
            pos = match self.buf.get(data_end..self.end).unwrap_or_default() {
                [b'\r', b'\n', ..] => data_end + 2,
                [b'\n', ..] => {
                    self.lenient(LeniencyKind::BareLf, data_end);
                    data_end + 1
                }
                [] | [b'\r'] => return Err(ChunkedError::UnexpectedEof { offset: self.end }),
                _ => return Err(ChunkedError::MissingDataCrlf { offset: data_end }),
            };
            self.out.info.chunks += 1;
        }
        // Trailer section: field lines until an empty line.
        loop {
            if pos >= self.end {
                // All data is in; only the final empty line is missing.
                self.lenient(LeniencyKind::MissingFinalCrlf, self.end);
                self.out.info.complete = true;
                return Ok(());
            }
            let (line_end, next) = self.line(pos)?;
            if line_end == pos {
                self.out.info.complete = true;
                self.out.info.excess = Span::new(next, self.end);
                return Ok(());
            }
            let line = self.buf.get(pos..line_end).unwrap_or_default();
            let colon = line
                .iter()
                .position(|&b| b == b':')
                .filter(|&c| c > 0 && line.iter().take(c).all(|&b| is_tchar(b)))
                .ok_or(ChunkedError::InvalidTrailer { offset: pos })?;
            let mut vs = pos + colon + 1;
            let mut ve = line_end;
            while vs < ve && matches!(self.buf.get(vs), Some(b' ' | b'\t')) {
                vs += 1;
            }
            while ve > vs && matches!(self.buf.get(ve - 1), Some(b' ' | b'\t')) {
                ve -= 1;
            }
            self.out.info.trailers.push(Trailer {
                name: Span::new(pos, pos + colon),
                value: Span::new(vs, ve),
            });
            pos = next;
        }
    }

    /// Records the first leniency.
    fn lenient(&mut self, kind: LeniencyKind, offset: usize) {
        if self.out.info.lenient.is_none() {
            self.out.info.lenient = Some(Leniency { kind, offset });
        }
    }

    /// Finds the line break ending the line at `pos`: `(line_end,
    /// next_line)`. CRLF, or a bare LF (recorded as a leniency).
    fn line(&mut self, pos: usize) -> Result<(usize, usize), ChunkedError> {
        let rest = self.buf.get(pos..self.end).unwrap_or_default();
        let Some(i) = rest.iter().position(|&b| b == b'\r' || b == b'\n') else {
            return Err(ChunkedError::UnexpectedEof { offset: self.end });
        };
        let at = pos + i;
        match (rest.get(i), rest.get(i + 1)) {
            (Some(b'\r'), Some(b'\n')) => Ok((at, at + 2)),
            (Some(b'\r'), None) => Err(ChunkedError::UnexpectedEof { offset: self.end }),
            (Some(b'\n'), _) => {
                self.lenient(LeniencyKind::BareLf, at);
                Ok((at, at + 1))
            }
            _ => Err(ChunkedError::BareLineEnding { offset: at }),
        }
    }

    /// Appends `start..end` to the output, up to the cap.
    fn copy(&mut self, start: usize, end: usize) {
        if let Some(spans) = self.spans.as_deref_mut() {
            if end > start {
                spans.push(Span::new(start, end));
            }
        }
        let room = self.cap.saturating_sub(self.out.data.len());
        let take = end.saturating_sub(start).min(room);
        if take < end.saturating_sub(start) {
            self.out.truncated = true;
        }
        if let Some(src) = self.buf.get(start..start + take) {
            self.out.data.extend_from_slice(src);
        }
    }
}

/// Parses the size of the chunk-size line `buf[start..end]` (no line break).
/// Also returns the offset of trailing whitespace not followed by an
/// extension (a leniency), if any.
fn chunk_size(
    buf: &[u8],
    start: usize,
    end: usize,
) -> Result<(usize, Option<usize>), ChunkedError> {
    let line = buf.get(start..end).unwrap_or_default();
    let digits = line.iter().take_while(|b| b.is_ascii_hexdigit()).count();
    if digits == 0 {
        return Err(ChunkedError::InvalidChunkSize { offset: start });
    }
    let mut size: u64 = 0;
    for &b in line.iter().take(digits) {
        // `digits` counts only hex digits, so `to_digit` succeeds.
        let d = u64::from(char::from(b).to_digit(16).unwrap_or(0));
        size = size
            .checked_mul(16)
            .and_then(|s| s.checked_add(d))
            .ok_or(ChunkedError::ChunkSizeOverflow { offset: start })?;
    }
    let rest = line.get(digits..).unwrap_or_default();
    let ws = rest
        .iter()
        .take_while(|&&b| b == b' ' || b == b'\t')
        .count();
    let trailing_ws = match rest.get(ws) {
        None if ws == 0 => None,
        None => Some(start + digits),
        Some(b';') => None,
        Some(_) => {
            return Err(ChunkedError::InvalidChunkSize {
                offset: start + digits + ws,
            })
        }
    };
    let size =
        usize::try_from(size).map_err(|_| ChunkedError::ChunkSizeOverflow { offset: start })?;
    Ok((size, trailing_ws))
}

/// RFC 9110 `tchar`.
fn is_tchar(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)
}
