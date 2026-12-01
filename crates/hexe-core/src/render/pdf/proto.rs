//! The bounded, length-prefixed protocol spoken between the parent and the
//! `hexe --render-worker pdf` subprocess (R7, design §4.8).
//!
//! The parent writes one [`WorkerRequest`] to the worker's stdin and reads
//! one response from its stdout; the worker never speaks first and never
//! writes anything else to stdout (logs go to stderr). Every length is a
//! `u32` little-endian and is checked against a hard cap before a single
//! byte is allocated, so a corrupt or hostile stream cannot make either
//! side allocate without bound.
//!
//! The payloads are deliberately tiny: the request carries the caps, a
//! **mode byte** (rasterise to pixels or extract text, R8) and the raw PDF;
//! the response carries either one PNG (the pages composited top to bottom,
//! scrolled by the Render pane) or the extracted text, plus a small header.
//! Nothing in here depends on the PDF engine, so it is cheap to test on its
//! own.

use std::io::{self, Read};

/// Request magic (`"HPDF"`).
const REQ_MAGIC: [u8; 4] = *b"HPDF";
/// Response magic (`"HPDR"`).
const RES_MAGIC: [u8; 4] = *b"HPDR";
/// Protocol version (2 since R8 added the mode byte and the text reply).
const VERSION: u8 = 2;

/// What the worker should do with the PDF (R8). The byte values are part of
/// the wire format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WorkerMode {
    /// Rasterise the first pages to a composite PNG (R7, `pdf.hayro`).
    #[default]
    Render = 0,
    /// Extract the page text (R8, `pdf.text`).
    Text = 1,
}

impl WorkerMode {
    /// The wire byte.
    fn byte(self) -> u8 {
        self as u8
    }

    /// The mode for a wire byte, or `None` for an unknown one.
    fn from_byte(b: u8) -> Option<WorkerMode> {
        match b {
            0 => Some(WorkerMode::Render),
            1 => Some(WorkerMode::Text),
            _ => None,
        }
    }
}

/// Hard cap on the PDF the worker will accept, bytes (design §4.8: input
/// ≤ 32 MiB). The parent refuses to send more and the worker refuses to
/// read more.
pub const MAX_PDF_BYTES: usize = 32 * 1024 * 1024;

/// Hard cap on the PNG the worker may return, bytes (defensive: the worker
/// is ours, but the reader is still bounded).
pub const MAX_PNG_BYTES: usize = 96 * 1024 * 1024;

/// Hard cap on the extracted text the worker may return, bytes (R8). The
/// worker stops extracting at this and the parent's view cuts further.
pub const MAX_TEXT_BYTES: usize = 1024 * 1024;

/// Longest error message carried back, bytes.
pub const MAX_MSG_BYTES: usize = 4 * 1024;

/// What the parent asks the worker to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerRequest {
    /// What to produce: pixels or text (R8).
    pub mode: WorkerMode,
    /// Most pages rendered or extracted (already clamped to `1..=20`).
    pub max_pages: u32,
    /// Rasterisation resolution, DPI (already clamped to `36..=200`).
    /// Ignored in [`WorkerMode::Text`].
    pub dpi: u32,
    /// Largest total output area, pixels, across the whole composite.
    /// Ignored in [`WorkerMode::Text`].
    pub max_total_pixels: u32,
    /// Largest side of the composite, pixels (width cap and height cap).
    /// Ignored in [`WorkerMode::Text`].
    pub max_side: u32,
    /// The raw PDF bytes (at most [`MAX_PDF_BYTES`]).
    pub pdf: Vec<u8>,
}

/// Either kind of worker reply (R8): the pixel composite, the extracted
/// text, or a worker-reported failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkerReply {
    /// A rasterised composite ([`WorkerMode::Render`]).
    Pixels(WorkerResponse),
    /// Extracted text ([`WorkerMode::Text`]).
    Text(TextResponse),
    /// The worker could not produce an output, and why.
    Error(String),
}

/// What the worker extracted in [`WorkerMode::Text`] (R8).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TextResponse {
    /// The extracted text (valid UTF-8, at most [`MAX_TEXT_BYTES`]).
    pub text: String,
    /// Pages the text was taken from.
    pub pages_rendered: u32,
    /// Pages the document has (more than `pages_rendered` when capped).
    pub pages_total: u32,
    /// True when extraction stopped at [`MAX_TEXT_BYTES`].
    pub truncated: bool,
}

/// What the worker produced: the composite PNG and what it covers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerResponse {
    /// The pages composited top to bottom, PNG-encoded.
    pub png: Vec<u8>,
    /// Pages actually drawn into the composite.
    pub pages_rendered: u32,
    /// Pages the document has (more than `pages_rendered` when capped).
    pub pages_total: u32,
    /// The composite's width, pixels.
    pub width: u32,
    /// The composite's height, pixels.
    pub height: u32,
}

/// A length read from the stream that was over its cap, or a short read.
fn too_large(what: &str, n: u64, cap: usize) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("render-worker {what} length {n} over the {cap}-byte cap"),
    )
}

fn write_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn read_u32<R: Read>(r: &mut R) -> io::Result<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}

/// Reads a `u32`-prefixed byte block, refusing a length over `cap`.
fn read_block<R: Read>(r: &mut R, what: &str, cap: usize) -> io::Result<Vec<u8>> {
    let n = read_u32(r)? as u64;
    if n > cap as u64 {
        return Err(too_large(what, n, cap));
    }
    let mut buf = vec![0u8; n as usize];
    r.read_exact(&mut buf)?;
    Ok(buf)
}

impl WorkerRequest {
    /// The request as bytes for the worker's stdin.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.pdf.len() + 32);
        out.extend_from_slice(&REQ_MAGIC);
        out.push(VERSION);
        out.push(self.mode.byte());
        write_u32(&mut out, self.max_pages);
        write_u32(&mut out, self.dpi);
        write_u32(&mut out, self.max_total_pixels);
        write_u32(&mut out, self.max_side);
        write_u32(&mut out, self.pdf.len() as u32);
        out.extend_from_slice(&self.pdf);
        out
    }

    /// Reads a request from the worker's stdin.
    pub fn read<R: Read>(r: &mut R) -> io::Result<WorkerRequest> {
        let mut magic = [0u8; 4];
        r.read_exact(&mut magic)?;
        if magic != REQ_MAGIC {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "render-worker request: bad magic",
            ));
        }
        let mut version = [0u8; 1];
        r.read_exact(&mut version)?;
        if version[0] != VERSION {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "render-worker request: unsupported version",
            ));
        }
        let mut mode = [0u8; 1];
        r.read_exact(&mut mode)?;
        let mode = WorkerMode::from_byte(mode[0]).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "render-worker request: unknown mode",
            )
        })?;
        let max_pages = read_u32(r)?;
        let dpi = read_u32(r)?;
        let max_total_pixels = read_u32(r)?;
        let max_side = read_u32(r)?;
        let pdf = read_block(r, "PDF", MAX_PDF_BYTES)?;
        Ok(WorkerRequest {
            mode,
            max_pages,
            dpi,
            max_total_pixels,
            max_side,
            pdf,
        })
    }
}

impl TextResponse {
    /// Encodes a text-extraction response.
    pub fn encode(&self) -> Vec<u8> {
        let bytes = self.text.as_bytes();
        let bytes = &bytes[..bytes.len().min(MAX_TEXT_BYTES)];
        let mut out = Vec::with_capacity(bytes.len() + 32);
        out.extend_from_slice(&RES_MAGIC);
        out.push(VERSION);
        out.push(2); // status: text
        write_u32(&mut out, self.pages_rendered);
        write_u32(&mut out, self.pages_total);
        out.push(u8::from(self.truncated));
        write_u32(&mut out, bytes.len() as u32);
        out.extend_from_slice(bytes);
        out
    }
}

impl WorkerResponse {
    /// Encodes a success response.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.png.len() + 32);
        out.extend_from_slice(&RES_MAGIC);
        out.push(VERSION);
        out.push(0); // status: ok
        write_u32(&mut out, self.pages_rendered);
        write_u32(&mut out, self.pages_total);
        write_u32(&mut out, self.width);
        write_u32(&mut out, self.height);
        write_u32(&mut out, self.png.len() as u32);
        out.extend_from_slice(&self.png);
        out
    }
}

/// Encodes a failure response carrying a one-line reason.
pub fn encode_error(msg: &str) -> Vec<u8> {
    let bytes = msg.as_bytes();
    let bytes = &bytes[..bytes.len().min(MAX_MSG_BYTES)];
    let mut out = Vec::with_capacity(bytes.len() + 16);
    out.extend_from_slice(&RES_MAGIC);
    out.push(VERSION);
    out.push(1); // status: error
    write_u32(&mut out, bytes.len() as u32);
    out.extend_from_slice(bytes);
    out
}

/// Reads a response from the worker's stdout: a [`WorkerReply`] (pixels,
/// text or a worker-reported failure). An I/O or protocol error is the
/// outer `io::Result::Err`.
pub fn read_response<R: Read>(r: &mut R) -> io::Result<WorkerReply> {
    let mut magic = [0u8; 4];
    r.read_exact(&mut magic)?;
    if magic != RES_MAGIC {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "render-worker response: bad magic",
        ));
    }
    let mut head = [0u8; 2];
    r.read_exact(&mut head)?;
    if head[0] != VERSION {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "render-worker response: unsupported version",
        ));
    }
    match head[1] {
        0 => {
            let pages_rendered = read_u32(r)?;
            let pages_total = read_u32(r)?;
            let width = read_u32(r)?;
            let height = read_u32(r)?;
            let png = read_block(r, "PNG", MAX_PNG_BYTES)?;
            Ok(WorkerReply::Pixels(WorkerResponse {
                png,
                pages_rendered,
                pages_total,
                width,
                height,
            }))
        }
        1 => {
            let msg = read_block(r, "message", MAX_MSG_BYTES)?;
            Ok(WorkerReply::Error(
                String::from_utf8_lossy(&msg).into_owned(),
            ))
        }
        2 => {
            let pages_rendered = read_u32(r)?;
            let pages_total = read_u32(r)?;
            let mut truncated = [0u8; 1];
            r.read_exact(&mut truncated)?;
            let text = read_block(r, "text", MAX_TEXT_BYTES)?;
            Ok(WorkerReply::Text(TextResponse {
                text: String::from_utf8_lossy(&text).into_owned(),
                pages_rendered,
                pages_total,
                truncated: truncated[0] != 0,
            }))
        }
        other => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("render-worker response: bad status {other}"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_round_trips() {
        for mode in [WorkerMode::Render, WorkerMode::Text] {
            let req = WorkerRequest {
                mode,
                max_pages: 5,
                dpi: 110,
                max_total_pixels: 16 * 1024 * 1024,
                max_side: 2048,
                pdf: b"%PDF-1.4 hello".to_vec(),
            };
            let mut bytes = &req.encode()[..];
            assert_eq!(WorkerRequest::read(&mut bytes).unwrap(), req);
        }
    }

    #[test]
    fn response_round_trips() {
        let res = WorkerResponse {
            png: vec![1, 2, 3, 4],
            pages_rendered: 3,
            pages_total: 7,
            width: 640,
            height: 1800,
        };
        let mut bytes = &res.encode()[..];
        assert_eq!(read_response(&mut bytes).unwrap(), WorkerReply::Pixels(res));
    }

    #[test]
    fn text_response_round_trips() {
        let res = TextResponse {
            text: "Hello hexe PDF\nsecond line".into(),
            pages_rendered: 2,
            pages_total: 9,
            truncated: true,
        };
        let mut bytes = &res.encode()[..];
        assert_eq!(read_response(&mut bytes).unwrap(), WorkerReply::Text(res));
    }

    #[test]
    fn error_round_trips() {
        let mut bytes = &encode_error("could not parse PDF")[..];
        assert_eq!(
            read_response(&mut bytes).unwrap(),
            WorkerReply::Error("could not parse PDF".into())
        );
    }

    #[test]
    fn oversize_pdf_length_is_refused_without_allocating() {
        // Magic + version + mode + four u32 caps, then a PDF length over cap.
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&REQ_MAGIC);
        bytes.push(VERSION);
        bytes.push(0); // mode: render
        for _ in 0..4 {
            write_u32(&mut bytes, 0);
        }
        write_u32(&mut bytes, MAX_PDF_BYTES as u32 + 1);
        let err = WorkerRequest::read(&mut &bytes[..]).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn unknown_mode_is_rejected() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&REQ_MAGIC);
        bytes.push(VERSION);
        bytes.push(9); // not a mode
        let err = WorkerRequest::read(&mut &bytes[..]).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn bad_magic_is_rejected() {
        let err = WorkerRequest::read(&mut &b"XXXX\x02"[..]).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        let err = read_response(&mut &b"XXXX\x02\x00"[..]).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn truncated_stream_is_an_error_not_a_panic() {
        assert!(WorkerRequest::read(&mut &b"HPD"[..]).is_err());
        let truncated = &WorkerRequest {
            mode: WorkerMode::Render,
            max_pages: 1,
            dpi: 72,
            max_total_pixels: 1,
            max_side: 1,
            pdf: vec![0; 10],
        }
        .encode()[..8];
        assert!(WorkerRequest::read(&mut &truncated[..]).is_err());
    }
}
