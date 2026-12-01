//! 16-colour SGR codes on the wire (QA-32).
//!
//! crossterm writes every colour, the 16 named ones included, as an
//! indexed colour: `ESC [ 38;5;9 m` for bright red. Terminals limited to 16
//! colours (the Linux console, old xterms) do not all understand `38;5`, so
//! [`SgrWriter`] rewrites indexed colours 0–15 into the classic codes as the
//! bytes leave: foreground `30–37` / `90–97`, background `40–47` /
//! `100–107`. Indexed colours from 16 up, 24-bit colours, underline colours
//! and everything that is not an SGR sequence pass through unchanged. The
//! two spellings mean the same colour on every terminal that knows both, so
//! the rewrite applies at every depth.
//!
//! The writer buffers until `flush` (ratatui flushes after each frame), so a
//! sequence split across `write` calls is rewritten whole. A buffer that
//! grows past [`SPILL`] without a flush is written out up to its last
//! complete sequence.

use std::io::{self, Write};

/// Buffered bytes past which `write` passes complete sequences on.
const SPILL: usize = 256 * 1024;
/// The longest SGR sequence rewritten; longer ones pass through as-is.
const MAX_SGR: usize = 256;

/// A writer that rewrites indexed colours 0–15 into 3x/4x/9x/10x SGR codes.
#[derive(Debug)]
pub struct SgrWriter<W: Write> {
    inner: W,
    buf: Vec<u8>,
    out: Vec<u8>,
}

impl<W: Write> SgrWriter<W> {
    /// Wraps `inner`.
    pub fn new(inner: W) -> Self {
        Self {
            inner,
            buf: Vec::new(),
            out: Vec::new(),
        }
    }

    /// Rewrites and writes out what is buffered; with `all` false, an
    /// incomplete escape sequence at the end stays buffered.
    fn drain(&mut self, all: bool) -> io::Result<()> {
        self.out.clear();
        let done = rewrite(&self.buf, &mut self.out, all);
        self.inner.write_all(&self.out)?;
        self.buf.drain(..done);
        Ok(())
    }
}

impl<W: Write> Write for SgrWriter<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(data);
        if self.buf.len() > SPILL {
            self.drain(false)?;
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.drain(true)?;
        self.inner.flush()
    }
}

impl<W: Write> Drop for SgrWriter<W> {
    fn drop(&mut self) {
        // Best effort: nothing to report an error to.
        let _ = self.flush();
    }
}

/// Copies `input` to `out`, rewriting SGR colour codes 0–15. Returns how
/// many input bytes were consumed: all of them when `all`, else up to an
/// escape sequence cut off by the end of `input`.
fn rewrite(input: &[u8], out: &mut Vec<u8>, all: bool) -> usize {
    let mut i = 0;
    while i < input.len() {
        let Some(esc) = input[i..].iter().position(|&b| b == 0x1b) else {
            out.extend_from_slice(&input[i..]);
            return input.len();
        };
        out.extend_from_slice(&input[i..i + esc]);
        i += esc;
        match csi_len(&input[i..]) {
            Csi::Complete(len) => {
                let seq = &input[i..i + len];
                match sgr_params(seq) {
                    Some(params) if len <= MAX_SGR => {
                        out.extend_from_slice(b"\x1b[");
                        out.extend_from_slice(&rewrite_params(params));
                        out.push(b'm');
                    }
                    _ => out.extend_from_slice(seq),
                }
                i += len;
            }
            Csi::Incomplete if !all => return i,
            Csi::Incomplete | Csi::Other => {
                out.push(0x1b);
                i += 1;
            }
        }
    }
    i
}

/// What starts at an ESC byte.
enum Csi {
    /// A whole CSI sequence of this many bytes.
    Complete(usize),
    /// The start of a CSI sequence cut off by the end of the input.
    Incomplete,
    /// Not a CSI sequence (or a malformed one): copy the ESC as-is.
    Other,
}

/// The length of the CSI sequence at the start of `s` (`s[0]` is ESC).
fn csi_len(s: &[u8]) -> Csi {
    match s.get(1) {
        None => return Csi::Incomplete,
        Some(b'[') => {}
        Some(_) => return Csi::Other,
    }
    for (n, &b) in s.iter().enumerate().skip(2) {
        match b {
            0x20..=0x3f => {}
            0x40..=0x7e => return Csi::Complete(n + 1),
            _ => return Csi::Other,
        }
    }
    Csi::Incomplete
}

/// The parameters of `seq` if it is an SGR sequence with only digits and
/// `;` (no `:` subparameters, private markers or intermediates).
fn sgr_params(seq: &[u8]) -> Option<&[u8]> {
    let params = seq.strip_prefix(b"\x1b[")?.strip_suffix(b"m")?;
    params
        .iter()
        .all(|&b| b.is_ascii_digit() || b == b';')
        .then_some(params)
}

/// `params` with `38;5;n` / `48;5;n` for n < 16 replaced by the 16-colour
/// codes; `38;2;r;g;b`, `58;…` and indexed colours from 16 up are kept.
fn rewrite_params(params: &[u8]) -> Vec<u8> {
    let parts: Vec<&[u8]> = params.split(|&b| b == b';').collect();
    let mut kept: Vec<Vec<u8>> = Vec::with_capacity(parts.len());
    let mut i = 0;
    while let Some(&p) = parts.get(i) {
        let base = match p {
            b"38" => Some((30u8, 90u8)),
            b"48" => Some((40, 100)),
            _ => None,
        };
        let mode = parts.get(i + 1).copied();
        let index = parts
            .get(i + 2)
            .and_then(|n| std::str::from_utf8(n).ok())
            .and_then(|n| n.parse::<u8>().ok());
        match (base, mode, index) {
            (Some((low, high)), Some(b"5"), Some(n)) if n < 16 => {
                let code = if n < 8 { low + n } else { high + (n - 8) };
                kept.push(code.to_string().into_bytes());
                i += 3;
            }
            // Extended colours take their arguments along, so an argument
            // is never read as a code of its own.
            (_, Some(b"5"), _) if matches!(p, b"38" | b"48" | b"58") => {
                kept.extend(parts.iter().skip(i).take(3).map(|s| s.to_vec()));
                i += 3;
            }
            (_, Some(b"2"), _) if matches!(p, b"38" | b"48" | b"58") => {
                kept.extend(parts.iter().skip(i).take(5).map(|s| s.to_vec()));
                i += 5;
            }
            _ => {
                kept.push(p.to_vec());
                i += 1;
            }
        }
    }
    kept.join(&b';')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rw(input: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        assert_eq!(rewrite(input, &mut out, true), input.len());
        out
    }

    #[test]
    fn indexed_colours_below_16_become_classic_codes() {
        assert_eq!(rw(b"\x1b[38;5;1m"), b"\x1b[31m");
        assert_eq!(rw(b"\x1b[38;5;9m"), b"\x1b[91m");
        assert_eq!(rw(b"\x1b[38;5;0m"), b"\x1b[30m");
        assert_eq!(rw(b"\x1b[38;5;15m"), b"\x1b[97m");
        assert_eq!(rw(b"\x1b[48;5;7m"), b"\x1b[47m");
        assert_eq!(rw(b"\x1b[48;5;8m"), b"\x1b[100m");
        // crossterm's SetColors: fg and bg in one sequence.
        assert_eq!(rw(b"\x1b[38;5;8;49m"), b"\x1b[90;49m");
        assert_eq!(rw(b"\x1b[38;5;11;48;5;4m"), b"\x1b[93;44m");
        assert_eq!(rw(b"\x1b[39;48;5;12m"), b"\x1b[39;104m");
    }

    #[test]
    fn everything_else_passes_through() {
        for same in [
            &b"\x1b[38;5;16m"[..],
            b"\x1b[48;5;208m",
            b"\x1b[38;2;1;5;9m",
            b"\x1b[58;5;3m",
            b"\x1b[1m",
            b"\x1b[0m",
            b"\x1b[m",
            b"\x1b[38:5:1m",
            b"\x1b[?25l",
            b"\x1b[3;7H",
            b"\x1b]52;c;aGk=\x07",
            b"plain text 38;5;1m",
            b"\x1bM",
            b"\x1b[38;5;999m",
            b"\x1b[38;5m",
            b"\x1b[38;5;m",
        ] {
            assert_eq!(rw(same), same, "{:?}", String::from_utf8_lossy(same));
        }
        // 24-bit arguments that look like a code are not rewritten.
        assert_eq!(rw(b"\x1b[38;2;38;5;1m"), b"\x1b[38;2;38;5;1m");
        assert_eq!(rw(b"\x1b[48;2;0;0;0;38;5;2m"), b"\x1b[48;2;0;0;0;32m");
    }

    #[test]
    fn text_around_sequences_is_kept() {
        assert_eq!(rw(b"a\x1b[38;5;2mb\x1b[48;5;3mc"), b"a\x1b[32mb\x1b[43mc");
        // A lone or trailing ESC is copied.
        assert_eq!(rw(b"x\x1b"), b"x\x1b");
        assert_eq!(rw(b"\x1b[38;5"), b"\x1b[38;5");
    }

    #[test]
    fn a_sequence_split_across_writes_is_rewritten_whole() -> io::Result<()> {
        let mut w = SgrWriter::new(Vec::new());
        for part in [&b"\x1b["[..], b"38;", b"5;", b"9", b"mX"] {
            w.write_all(part)?;
        }
        w.flush()?;
        assert_eq!(w.inner, b"\x1b[91mX");
        Ok(())
    }

    #[test]
    fn a_large_buffer_spills_but_keeps_the_cut_sequence() -> io::Result<()> {
        let mut w = SgrWriter::new(Vec::new());
        let mut data = vec![b'a'; SPILL];
        data.extend_from_slice(b"\x1b[38;");
        w.write_all(&data)?;
        assert_eq!(w.inner.len(), SPILL, "text written, the cut sequence kept");
        w.write_all(b"5;1m")?;
        w.flush()?;
        assert!(w.inner.ends_with(b"a\x1b[31m"));
        Ok(())
    }

    proptest::proptest! {
        #[test]
        fn never_panics_and_keeps_non_sgr_bytes(data in proptest::collection::vec(proptest::num::u8::ANY, 0..256)) {
            let mut out = Vec::new();
            proptest::prop_assert_eq!(rewrite(&data, &mut out, true), data.len());
            if !data.contains(&b'm') {
                proptest::prop_assert_eq!(out, data);
            }
        }
    }
}
