//! `hexdump-encode`, `hexdump-decode`: bytes ↔ a hex dump (offset, hex
//! bytes, printable ASCII).
//!
//! With its default arguments `hexdump-encode` is the Transmuter's
//! [`Transform::HexDump`] byte for byte (`hexdump -C` layout; a test pins
//! it). It is written here rather than adapted so that the output is built
//! against the cap and the width, case and layout can vary.

use regex::bytes::{Regex, RegexBuilder};
use serde_json::Value;

use crate::ops::{ArgKind, ArgSpec, ArgsError, Choice, OpCx, OpError, OpGroup, OpSpec, Operation};
use crate::transmuter::Transform;

use super::common::{flag, int, typed, usize_arg, Out};

/// Widest row, in bytes.
const MAX_WIDTH: i64 = 65536;

const ENCODE_ARGS: &[ArgSpec] = &[
    int(
        "width",
        "Width",
        "Bytes per row",
        (1, MAX_WIDTH, 16),
    ),
    flag(
        "upper_case",
        "Upper case hex",
        "Write offsets and bytes with A-F",
        false,
    ),
    flag(
        "final_length",
        "Include final length",
        "Add a last line with the total length as an offset",
        false,
    ),
    ArgSpec {
        key: "layout",
        label: "Layout",
        help: "Canonical is hexdump -C (a gap every 8 bytes, every line ends in a newline); compact has no gap and no final newline",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice {
            choices: &[
                Choice {
                    value: "canonical",
                    label: "Canonical",
                },
                Choice {
                    value: "compact",
                    label: "Compact",
                },
            ],
            default: "canonical",
        },
    },
];

/// Registry entry for encoding.
pub(super) const ENCODE: OpSpec = OpSpec {
    id: "hexdump-encode",
    help: "Show bytes as a hex dump",
    description: "Writes rows of an 8-digit hex offset, the bytes in hex and their printable ASCII between | bars (every other byte is a dot). The canonical layout is that of hexdump -C; the compact one is CyberChef's To Hexdump in UNIX format. Any bytes are accepted, UTF-8 or not.",
    title: "Hex dump",
    group: OpGroup::Encoding,
    names: &["To Hexdump", "hex-dump"],
    keywords: &["xxd", "hexdump", "od", "dump"],
    args: ENCODE_ARGS,
    build: build_encode,
    summary: None,
};

/// Registry entry for decoding.
pub(super) const DECODE: OpSpec = OpSpec {
    id: "hexdump-decode",
    help: "Read a hex dump back into bytes",
    description: "Reads the hex bytes of every line that looks like a hex dump row: an optional offset, then bytes in pairs (hexdump -C, with or without the middle gap or dash) or in groups of four digits (xxd). The ASCII column and every other line are ignored, so text that is no hex dump gives nothing; it never fails. Non-UTF-8 bytes are ignored like any other.",
    title: "Hex dump decode",
    group: OpGroup::Encoding,
    names: &["From Hexdump"],
    keywords: &["xxd", "hexdump", "od", "dump"],
    args: &[],
    build: build_decode,
    summary: None,
};

/// `hexdump-encode`, built.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Encode {
    width: usize,
    upper_case: bool,
    final_length: bool,
    compact: bool,
}

/// What [`Transform::HexDump`] does.
const TRANSMUTER_LAYOUT: Encode = Encode {
    width: 16,
    upper_case: false,
    final_length: false,
    compact: false,
};

impl Encode {
    fn offset(&self, out: &mut Out<'_, '_>, offset: usize) -> Result<(), OpError> {
        let text = if self.upper_case {
            format!("{offset:08X}")
        } else {
            format!("{offset:08x}")
        };
        out.push(text.as_bytes())
    }

    fn go(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let digits: &[u8; 16] = if self.upper_case {
            b"0123456789ABCDEF"
        } else {
            b"0123456789abcdef"
        };
        let digit = |nibble: u8| {
            digits
                .get(usize::from(nibble & 0x0f))
                .copied()
                .unwrap_or(b'0')
        };
        let mut out = Out::new(cx, input.len().saturating_mul(5));
        let width = self.width.max(1);
        for (row, chunk) in input.chunks(width).enumerate() {
            if self.compact && row > 0 {
                out.byte(b'\n')?;
            }
            self.offset(&mut out, row.saturating_mul(width))?;
            out.push(b"  ")?;
            for col in 0..width {
                match chunk.get(col) {
                    Some(&b) => out.push(&[digit(b >> 4), digit(b), b' '])?,
                    None => out.push(b"   ")?,
                }
                if !self.compact && col % 8 == 7 && col + 1 < width {
                    out.byte(b' ')?;
                }
            }
            out.push(b" |")?;
            for &b in chunk {
                out.byte(if b.is_ascii_graphic() || b == b' ' {
                    b
                } else {
                    b'.'
                })?;
            }
            out.byte(b'|')?;
            if !self.compact {
                out.byte(b'\n')?;
            }
        }
        if self.final_length && !input.is_empty() {
            if self.compact {
                out.byte(b'\n')?;
            }
            self.offset(&mut out, input.len())?;
            if !self.compact {
                out.byte(b'\n')?;
            }
        }
        Ok(out.finish())
    }
}

impl Operation for Encode {
    fn id(&self) -> &str {
        ENCODE.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.go(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        self.go(input, cx)
    }

    fn transform(&self) -> Option<Transform> {
        (*self == TRANSMUTER_LAYOUT).then_some(Transform::HexDump)
    }
}

/// One hex dump row, case-insensitive, at the start of a line: an optional
/// offset (4–16 hex digits, optional `h`, optional `:`), blanks, then the
/// bytes (group 1) as
/// - 1–8 pairs, a blank or a `XX-` pair, 1–8 pairs (two columns), or
/// - groups of four digits and an optional last pair (xxd), or
/// - pairs separated by single spaces.
const ROW: &str = r"(?im-u)^\s*(?:[0-9a-f]{4,16}h?:?)?[ \t]+((?:[0-9a-f]{2} ){1,8}(?:[ \t]|[0-9a-f]{2}-)(?:[0-9a-f]{2} ){1,8}|(?:[0-9a-f]{4} )+(?:[0-9a-f]{2})?|(?:[0-9a-f]{2} )*[0-9a-f]{2})";

/// `hexdump-decode`, built.
#[derive(Debug, Clone)]
struct Decode {
    row: Regex,
}

impl Decode {
    fn go(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        // The scan for rows is the regex crate's (linear, not interruptible).
        cx.check()?;
        let mut out = Out::new(cx, input.len() / 4);
        let mut last = 0;
        for caps in self.row.captures_iter(input) {
            let Some(bytes) = caps.get(1) else {
                continue;
            };
            out.work(bytes.end().saturating_sub(last))?;
            last = bytes.end();
            let mut high: Option<u8> = None;
            for &b in bytes.as_bytes() {
                // A radix-16 digit is below 16.
                let nibble = char::from(b)
                    .to_digit(16)
                    .and_then(|d| u8::try_from(d).ok());
                match (nibble, high.take()) {
                    (Some(low), Some(h)) => out.byte(h << 4 | low)?,
                    (Some(n), None) => high = Some(n),
                    (None, _) => {}
                }
            }
        }
        Ok(out.finish())
    }
}

super::common::impl_operation!(Decode, DECODE);

fn build_encode(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(ENCODE_ARGS, args)?;
    Ok(Box::new(Encode {
        width: usize_arg(&args, "width").max(1),
        upper_case: args.flag("upper_case"),
        final_length: args.flag("final_length"),
        compact: args.choice("layout") == "compact",
    }))
}

fn build_decode(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    typed(DECODE.args, args)?;
    let row = RegexBuilder::new(ROW)
        .size_limit(1 << 20)
        .build()
        .map_err(|e| ArgsError::Regex(e.to_string()))?;
    Ok(Box::new(Decode { row }))
}
