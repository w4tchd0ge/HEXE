//! What the legacy ciphers (DES, Triple DES, Blowfish, RC4) share: the
//! formats a key or IV is written in, the raw-or-hex choice for the data,
//! and CyberChef's lenient reading of hex input.
//!
//! AES has its own copy of these rules in `aes.rs`; the two agree, and the
//! known-answer tests of both pin them.

use std::borrow::Cow;

use super::push_hex;
use crate::ops::{ByteFormat, Capped, Choice, OpError};

/// What a decryption that does not work out says. It is the same for a bad
/// key and bad padding, and names no argument value.
pub(super) const UNABLE: &str = "unable to decrypt the input with these parameters";

/// The formats a key or an IV may be written in (CyberChef's four).
pub(super) const BYTE_FORMATS: &[ByteFormat] = &[
    ByteFormat::Hex,
    ByteFormat::Utf8,
    ByteFormat::Latin1,
    ByteFormat::Base64,
];

/// The choice between the bytes as they are and hex text.
pub(super) const RAW_OR_HEX: &[Choice] = &[
    Choice {
        value: "raw",
        label: "Raw",
    },
    Choice {
        value: "hex",
        label: "Hex",
    },
];

/// How the data is read and written: raw bytes or hex text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Io {
    /// The input is hex text, read leniently.
    pub(super) input_hex: bool,
    /// The output is lower-case hex without separators.
    pub(super) output_hex: bool,
}

impl Io {
    /// The input as bytes.
    pub(super) fn read<'a>(&self, input: &'a [u8]) -> Cow<'a, [u8]> {
        if self.input_hex {
            Cow::Owned(lenient_hex(input))
        } else {
            Cow::Borrowed(input)
        }
    }

    /// `n` raw bytes as they are written: doubled by hex.
    pub(super) fn written(&self, n: usize) -> usize {
        if self.output_hex {
            n.saturating_mul(2)
        } else {
            n
        }
    }

    /// `bytes` written raw or as hex, under `limit`.
    pub(super) fn write(&self, bytes: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        let mut out = Capped::new(limit, self.written(bytes.len()));
        if self.output_hex {
            push_hex(&mut out, bytes)?;
        } else {
            out.push(bytes)?;
        }
        Ok(out.into_inner())
    }
}

/// Reads hex the way CyberChef does by default: `0x` and every byte that is
/// not a hex digit separate runs of digits, each run is read two digits at a
/// time, and a last single digit of a run is a byte of its own.
pub(super) fn lenient_hex(input: &[u8]) -> Vec<u8> {
    fn nibble(b: u8) -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    }
    let mut out = Vec::with_capacity(input.len() / 2);
    let mut high: Option<u8> = None;
    let mut rest = input;
    while let Some((&b, tail)) = rest.split_first() {
        rest = tail;
        // `0x` (or `0X`) is a separator, not a digit and a letter.
        if b == b'0' && matches!(tail.first(), Some(b'x' | b'X')) {
            out.extend(high.take());
            rest = tail.get(1..).unwrap_or_default();
            continue;
        }
        match nibble(b) {
            Some(n) => match high.take() {
                Some(h) => out.push(h << 4 | n),
                None => high = Some(n),
            },
            None => out.extend(high.take()),
        }
    }
    out.extend(high);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lenient_hex_reads_runs_and_separators() {
        assert_eq!(lenient_hex(b"00ff"), [0x00, 0xFF]);
        assert_eq!(lenient_hex(b"0x41 0x42"), [0x41, 0x42]);
        assert_eq!(lenient_hex(b"a b c"), [0x0A, 0x0B, 0x0C]);
        assert_eq!(lenient_hex(b"abc"), [0xAB, 0x0C]);
        assert_eq!(lenient_hex(b"DE:AD\nbe-ef"), [0xDE, 0xAD, 0xBE, 0xEF]);
        assert_eq!(lenient_hex(b""), [0u8; 0]);
        assert_eq!(lenient_hex(b"zz\xFF"), [0u8; 0]);
        assert_eq!(lenient_hex(b"0"), [0x00]);
        assert_eq!(lenient_hex(b"0x"), [0u8; 0]);
    }

    #[test]
    fn io_writes_raw_or_hex_under_the_cap() {
        let hex = Io {
            input_hex: true,
            output_hex: true,
        };
        assert_eq!(hex.read(b"4142").as_ref(), b"AB");
        assert_eq!(hex.write(b"AB", 4).expect("fits"), b"4142");
        assert!(matches!(
            hex.write(b"AB", 3),
            Err(OpError::OutputTooLarge { limit: 3 })
        ));
        let raw = Io {
            input_hex: false,
            output_hex: false,
        };
        assert_eq!(raw.read(b"4142").as_ref(), b"4142");
        assert_eq!(raw.write(b"AB", 2).expect("fits"), b"AB");
    }
}
