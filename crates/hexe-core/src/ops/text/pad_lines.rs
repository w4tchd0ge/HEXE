//! `pad-lines`: add a fixed number of pad characters to the start or the
//! end of every line.
//!
//! Lines are the stretches between line feeds (a carriage return belongs to
//! its line, so End padding goes after it). Length counts characters of the
//! pad text, taken in turn and starting over when it runs out: length 5 of
//! `ab` is `ababa`. A character is a UTF-8 sequence, or one byte that is
//! not part of one.

use serde_json::Value;

use super::lines::{char_len, wide, Ticker};
use crate::ops::{
    ArgKind, ArgSpec, Args, ArgsError, ByteFormat, Capped, Choice, Cost, OpCx, OpError, OpGroup,
    OpSpec, Operation, MAX_OUTPUT,
};

/// Largest Length.
pub(super) const MAX_LENGTH: i64 = 1_000_000;
/// Longest pad text, in bytes.
const MAX_PAD: usize = 16;
/// The pad is written in blocks of about this many bytes.
const BLOCK: usize = 4096;

const ARGS: &[ArgSpec] = &[
    ArgSpec {
        key: "position",
        label: "Position",
        help: "Which end of each line is padded.",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice {
            choices: &[
                Choice {
                    value: "start",
                    label: "Start",
                },
                Choice {
                    value: "end",
                    label: "End",
                },
            ],
            default: "start",
        },
    },
    ArgSpec {
        key: "length",
        label: "Length",
        help: "How many pad characters each line gets.",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Int {
            min: 0,
            max: MAX_LENGTH,
            default: 5,
        },
    },
    ArgSpec {
        key: "character",
        label: "Character",
        help: "The pad text (\\n \\r \\t \\0 \\\\ \\xNN are escapes); more than one character is repeated in turn.",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bytes {
            max: MAX_PAD,
            formats: &[
                ByteFormat::Escaped,
                ByteFormat::Utf8,
                ByteFormat::Hex,
                ByteFormat::Base64,
            ],
            default_format: ByteFormat::Escaped,
            default: " ",
        },
    },
];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "pad-lines",
    title: "Pad lines",
    group: OpGroup::Text,
    help: "Add characters to the start or end of each line",
    description: "Adds the given number of pad characters to the start or the end of every line (lines end at a line feed; a carriage return stays part of its line). A pad text of several characters is repeated in turn and cut to the length. Lines are never decoded: bytes that are not valid UTF-8 pass through, and in the pad text such a byte counts as one character.",
    names: &[],
    keywords: &["indent", "prefix", "suffix", "padding", "align"],
    args: ARGS,
    build,
    summary: None,
};

/// A built `pad-lines`.
#[derive(Debug, Clone)]
struct PadLines {
    at_end: bool,
    /// The pad text repeated to about [`BLOCK`] bytes (a whole number of
    /// repeats); empty when there is nothing to add.
    block: Vec<u8>,
    /// Bytes of padding per line.
    pad_len: usize,
}

fn build(raw: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = Args::parse(ARGS, raw)?;
    let unit = args.bytes("character");
    let length = usize::try_from(args.int("length")).unwrap_or(0);
    // The byte offset after each character of the pad text.
    let mut ends = Vec::new();
    let mut pos = 0;
    while let Some(rest) = unit.get(pos..).filter(|r| !r.is_empty()) {
        pos += char_len(rest).max(1);
        ends.push(pos);
    }
    let (pad_len, block) = match ends.len() {
        0 => (0, Vec::new()),
        chars => {
            let partial = match length % chars {
                0 => 0,
                n => ends.get(n - 1).copied().unwrap_or(0),
            };
            let pad_len = (length / chars)
                .saturating_mul(unit.len())
                .saturating_add(partial);
            (pad_len, unit.repeat(BLOCK.div_ceil(unit.len())))
        }
    };
    Ok(Box::new(PadLines {
        at_end: args.choice("position") == "end",
        block: if pad_len == 0 { Vec::new() } else { block },
        pad_len,
    }))
}

impl PadLines {
    /// Appends one line's padding.
    fn pad(&self, out: &mut Capped) -> Result<(), OpError> {
        if self.block.is_empty() {
            return Ok(());
        }
        // The block is whole repeats of the pad text, so any number of
        // blocks followed by the start of one is the pad text in turn.
        for _ in 0..self.pad_len / self.block.len() {
            out.push(&self.block)?;
        }
        out.push(
            self.block
                .get(..self.pad_len % self.block.len())
                .unwrap_or_default(),
        )
    }
}

impl Operation for PadLines {
    fn id(&self) -> &str {
        SPEC.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let mut out = Capped::new(cx.limit, input.len());
        let mut ticker = Ticker::new(cx);
        for (i, line) in input.split(|b| *b == b'\n').enumerate() {
            if i > 0 {
                out.push_byte(b'\n')?;
            }
            if self.at_end {
                out.push(line)?;
                self.pad(&mut out)?;
            } else {
                self.pad(&mut out)?;
                out.push(line)?;
            }
            ticker.tick(line.len().saturating_add(self.pad_len) + 1)?;
        }
        Ok(out.into_inner())
    }

    fn cost(&self, input_len: usize) -> Cost {
        // Every line (at most one per input byte, plus one) gets the
        // padding; no more than the largest output is ever written.
        let padding = wide(input_len)
            .saturating_add(1)
            .saturating_mul(wide(self.pad_len))
            .min(wide(MAX_OUTPUT));
        Cost {
            work: Cost::linear(input_len).work.saturating_add(padding / 64),
            memory: 0,
        }
    }
}
