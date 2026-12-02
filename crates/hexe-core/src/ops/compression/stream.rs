//! Shared plumbing of the compression operations: draining a decoder under
//! the step's output cap with cancellation checks, a writer that refuses to
//! grow past the cap (for the compressors), containment of third-party
//! decoders, and the argument specs several operations share.
//!
//! Every decoder here is read through [`drain`]: it pulls at most 64 KiB at
//! a time into a [`Capped`] buffer, so a decompression bomb stops one read
//! past the cap (never holding more than the cap plus 64 KiB), and the run's
//! cancel flag and deadline are checked between reads.

use std::io::{self, Read, Write};

use crate::contain::contained;
use crate::ops::{ArgKind, ArgSpec, Capped, Choice, Cost, OpCx, OpError};
use crate::transmuter::DecodeError;

/// Bytes read from a decoder (or fed to an encoder) between two
/// cancellation checks.
pub(super) const STEP: usize = 64 * 1024;

/// What an inflater holds besides its output: the 32 KiB window and the
/// decoder state (miniz_oxide's `InflateState` is about 43 KiB).
pub(super) const INFLATE_STATE: u64 = 128 * 1024;

/// What a deflater holds: miniz_oxide's compressor (dictionary, hash
/// chains, the LZ code buffer and Huffman tables, about 330 KiB).
pub(super) const DEFLATE_STATE: u64 = 512 * 1024;

/// Reads `reader` to its end into a buffer capped at `cx.limit`, checking
/// for cancellation every [`STEP`] bytes. A read error becomes a
/// [`DecodeError::Decompress`] prefixed with `what` (`"bzip2"`).
pub(super) fn drain<R: Read>(mut reader: R, what: &str, cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
    let mut out = Capped::new(cx.limit, STEP);
    drain_into(&mut reader, &mut out, what, cx)?;
    Ok(out.into_inner())
}

/// [`drain`] appending to `out`, leaving `reader` to the caller (to see
/// what it did not consume).
pub(super) fn drain_into<R: Read>(
    reader: &mut R,
    out: &mut Capped,
    what: &str,
    cx: &OpCx<'_>,
) -> Result<(), OpError> {
    let mut buf = vec![0u8; STEP];
    loop {
        cx.check()?;
        let n = match reader.read(&mut buf) {
            Ok(0) => return Ok(()),
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(read_failed(what, &e)),
        };
        out.push(buf.get(..n).unwrap_or_default())?;
    }
}

/// How [`read_failed`] words a decoder's refusal for its memory limit.
pub(super) const OUT_OF_MEMORY: &str = "the stream needs more memory than the memory limit";

/// A decoder's I/O error as an [`OpError`]; a refusal for the memory limit
/// (kind `OutOfMemory`, before anything is allocated) is said plainly.
pub(super) fn read_failed(what: &str, e: &io::Error) -> OpError {
    if e.kind() == io::ErrorKind::OutOfMemory {
        return failed(what, &OUT_OF_MEMORY);
    }
    if let Some(lz4) = e
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<lz4_flex::frame::Error>())
    {
        return failed(what, &lz4_message(lz4));
    }
    failed(what, e)
}

/// An `lz4_flex` frame error in plain words (its `Display` prints `Debug`
/// text such as `ContentLengthError { expected: 5, actual: 3 }`).
fn lz4_message(e: &lz4_flex::frame::Error) -> String {
    use lz4_flex::frame::Error as E;
    match e {
        E::CompressionError(_) => "compression failed".to_owned(),
        E::DecompressionError(_) => "a block's data is corrupt".to_owned(),
        E::IoError(e) => e.to_string(),
        E::UnsupportedBlocksize(n) => format!("unsupported block size code {n}"),
        E::UnsupportedVersion(n) => format!("unsupported frame version {n}"),
        E::WrongMagicNumber => "not an LZ4 frame (wrong magic number)".to_owned(),
        E::ReservedBitsSet => "reserved bits are set in the frame header".to_owned(),
        E::InvalidBlockInfo => "a block header is malformed".to_owned(),
        E::BlockTooBig => "a block is larger than the frame's block size".to_owned(),
        E::HeaderChecksumError => "the frame header checksum does not match".to_owned(),
        E::BlockChecksumError => "a block checksum does not match".to_owned(),
        E::ContentChecksumError => "the content checksum does not match".to_owned(),
        E::SkippableFrame(_) => "skippable frames are not read".to_owned(),
        E::DictionaryNotSupported => "frames with a dictionary id are not read".to_owned(),
        E::ContentLengthError { expected, actual } => {
            format!("the frame says {expected} bytes of content and {actual} were decoded")
        }
        _ => "the frame is malformed".to_owned(),
    }
}

/// A decoder's failure as an [`OpError`]: `"<what>: <reason>"`.
pub(super) fn failed(what: &str, e: &dyn std::fmt::Display) -> OpError {
    OpError::Decode(DecodeError::Decompress(format!("{what}: {e}")))
}

/// Runs third-party decoding code under [`contained`]: a panic in the crate
/// on hostile input becomes this step's error, not the session's end.
pub(super) fn guarded(
    what: &str,
    f: impl FnOnce() -> Result<Vec<u8>, OpError>,
) -> Result<Vec<u8>, OpError> {
    contained(f).unwrap_or_else(|panic| Err(failed(what, &format!("decoder failed ({panic})"))))
}

/// A [`Write`] sink that refuses to grow past a limit. A compressor writes
/// into `&mut CappedWriter` and fails with an I/O error once its output
/// would pass the cap; [`finish`](Self::finish) then reports the cap as
/// [`OpError::OutputTooLarge`], whatever error the compressor made of it.
#[derive(Debug)]
pub(super) struct CappedWriter {
    buf: Vec<u8>,
    limit: usize,
    over: bool,
}

impl CappedWriter {
    /// An empty sink for at most `limit` bytes, reserving `hint` (capped).
    pub(super) fn new(limit: usize, hint: usize) -> Self {
        Self {
            buf: Vec::with_capacity(hint.min(limit)),
            limit,
            over: false,
        }
    }

    /// The output, or why the compressor stopped: the cap when the sink
    /// refused a write, else the compressor's own `result`.
    pub(super) fn finish(self, result: Result<(), OpError>) -> Result<Vec<u8>, OpError> {
        if self.over {
            return Err(OpError::OutputTooLarge { limit: self.limit });
        }
        result.map(|()| self.buf)
    }
}

impl Write for CappedWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if data.len() > self.limit.saturating_sub(self.buf.len()) {
            self.over = true;
            return Err(io::Error::other("output cap reached"));
        }
        self.buf.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A compressor's failure as an [`OpError`].
pub(super) fn compress_failed(e: &dyn std::fmt::Display) -> OpError {
    OpError::Refused(format!("compression failed: {e}"))
}

/// Feeds `input` to `sink` [`STEP`] bytes at a time, checking for
/// cancellation between pieces.
pub(super) fn feed<W: Write>(sink: &mut W, input: &[u8], cx: &OpCx<'_>) -> Result<(), OpError> {
    for piece in input.chunks(STEP) {
        cx.check()?;
        sink.write_all(piece).map_err(|e| compress_failed(&e))?;
    }
    Ok(())
}

/// The cost of a stream compressor: `passes` work units per 64 bytes of
/// input, and `memory` bytes of state.
pub(super) fn encoder_cost(input_len: usize, passes: u64, memory: u64) -> Cost {
    let base = Cost::linear(input_len);
    Cost {
        work: base.work.saturating_mul(passes),
        memory,
    }
}

/// A decoder's cost: linear in the input (the output is charged as it is
/// produced), plus `memory` bytes of state and the [`drain`] buffer.
pub(super) fn decoder_cost(input_len: usize, memory: u64) -> Cost {
    Cost {
        memory: memory.saturating_add(STEP as u64),
        ..Cost::linear(input_len)
    }
}

/// The deflate `level` argument of the gzip, zlib and raw deflate
/// compressors: CyberChef's "Compression type", less "Fixed Huffman
/// Coding", which `flate2` cannot write.
pub(super) const LEVEL: ArgSpec<'static> = ArgSpec {
    key: "level",
    label: "Compression type",
    help: "Dynamic Huffman (zlib level 6) or stored blocks (no compression)",
    secret: false,
    required: false,
    random_len: None,
    kind: ArgKind::Choice {
        choices: &[
            Choice {
                value: "dynamic",
                label: "Dynamic Huffman",
            },
            Choice {
                value: "none",
                label: "None (store)",
            },
        ],
        default: "dynamic",
    },
};

/// The `flate2` level for a [`LEVEL`] value.
pub(super) fn flate_level(choice: &str) -> flate2::Compression {
    match choice {
        "none" => flate2::Compression::none(),
        _ => flate2::Compression::default(),
    }
}

/// Largest `start_index` accepted (2^30; no input is that long).
pub(super) const MAX_START: i64 = 1 << 30;

/// CyberChef's inflate "Start index": decoding starts this many bytes into
/// the input.
pub(super) const START_INDEX: ArgSpec<'static> = ArgSpec {
    key: "start_index",
    label: "Start index",
    help: "Skip this many bytes of the input before decoding",
    secret: false,
    required: false,
    random_len: None,
    kind: ArgKind::Int {
        min: 0,
        max: MAX_START,
        default: 0,
    },
};

/// `input` from byte `start` on, or the error for a start past its end.
pub(super) fn from_start(input: &[u8], start: usize) -> Result<&[u8], OpError> {
    input.get(start..).ok_or_else(|| OpError::Invalid {
        offset: input.len(),
        message: format!("the start index {start} is past the end of the input"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_capped_writer_refuses_past_its_limit_and_says_so() {
        let mut w = CappedWriter::new(4, 0);
        assert!(w.write_all(b"abcd").is_ok());
        let r = w.write_all(b"e").map_err(|e| compress_failed(&e));
        assert!(r.is_err());
        assert_eq!(w.finish(r), Err(OpError::OutputTooLarge { limit: 4 }));
        let mut w = CappedWriter::new(4, 0);
        assert!(w.write_all(b"ab").is_ok());
        assert_eq!(w.finish(Ok(())), Ok(b"ab".to_vec()));
    }

    #[test]
    fn drain_stops_one_read_past_the_cap() {
        let big = vec![7u8; 3 * STEP];
        let cx = OpCx::capped(STEP + 1);
        assert_eq!(
            drain(big.as_slice(), "t", &cx),
            Err(OpError::OutputTooLarge { limit: STEP + 1 })
        );
        assert_eq!(
            drain(&big[..STEP + 1], "t", &cx).map(|v| v.len()),
            Ok(STEP + 1)
        );
    }

    #[test]
    fn a_contained_panic_is_the_step_error() {
        let e = guarded("t", || panic!("boom")).expect_err("contained");
        assert_eq!(
            e.to_string(),
            "decompression failed: t: decoder failed (boom)"
        );
    }

    #[test]
    fn cancellation_stops_drain_and_feed() {
        use std::sync::atomic::AtomicBool;
        let cancel = AtomicBool::new(true);
        let cx = OpCx {
            limit: 100,
            cancel: &cancel,
            deadline: None,
            memory: crate::ops::NO_MEMORY_BUDGET,
        };
        assert_eq!(drain(&b"abc"[..], "t", &cx), Err(OpError::Cancelled));
        let mut w = CappedWriter::new(100, 0);
        assert_eq!(feed(&mut w, b"abc", &cx), Err(OpError::Cancelled));
    }

    #[test]
    fn a_start_past_the_end_is_an_input_error() {
        assert_eq!(from_start(b"abc", 3), Ok(&b""[..]));
        assert!(matches!(
            from_start(b"abc", 4),
            Err(OpError::Invalid { offset: 3, .. })
        ));
    }
}
