//! `reverse`: reverse the input by byte, by character or by line.
//!
//! By character keeps every UTF-8 sequence intact (a byte that is not part
//! of one is a character of its own), so reversing text twice gives it
//! back. That does not hold for every byte string: stray bytes can come to
//! form a character once reversed (`A9 C3` becomes `C3 A9`), and then stay
//! together. By byte and by line are their own inverse for any bytes. By
//! line reverses the order of the lines between line feeds; the bytes of a
//! line, a carriage return included, stay as they are.

use serde_json::Value;

use super::lines::{char_len, Ticker};
use crate::ops::{
    ArgKind, ArgSpec, Args, ArgsError, Capped, Choice, OpCx, OpError, OpGroup, OpSpec, Operation,
};

const ARGS: &[ArgSpec] = &[ArgSpec {
    key: "by",
    label: "By",
    help: "What is turned around: single bytes, UTF-8 characters, or whole lines.",
    secret: false,
    required: false,
    random_len: None,
    kind: ArgKind::Choice {
        choices: &[
            Choice {
                value: "byte",
                label: "Byte",
            },
            Choice {
                value: "character",
                label: "Character",
            },
            Choice {
                value: "line",
                label: "Line",
            },
        ],
        default: "character",
    },
}];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "reverse",
    title: "Reverse",
    group: OpGroup::Text,
    help: "Reverse by byte, character or line",
    description: "Reverses the input. By byte turns the bytes around. By character turns the UTF-8 characters around and keeps each one intact; a byte that is not valid UTF-8 counts as one character and is kept as it is. By line reverses the order of the lines between line feeds (a carriage return stays with its line).",
    names: &[],
    keywords: &["rev", "tac", "backwards", "mirror"],
    args: ARGS,
    build,
    summary: None,
};

/// What is turned around.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum By {
    Byte,
    Character,
    Line,
}

/// A built `reverse`.
#[derive(Debug, Clone, Copy)]
struct Reverse {
    by: By,
}

fn build(raw: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = Args::parse(ARGS, raw)?;
    Ok(Box::new(Reverse {
        by: match args.choice("by") {
            "byte" => By::Byte,
            "line" => By::Line,
            _ => By::Character,
        },
    }))
}

impl Operation for Reverse {
    fn id(&self) -> &str {
        SPEC.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        // Every mode gives exactly as many bytes as it got.
        if input.len() > cx.limit {
            return Err(OpError::OutputTooLarge { limit: cx.limit });
        }
        let mut ticker = Ticker::new(cx);
        match self.by {
            By::Byte => {
                cx.check()?;
                Ok(input.iter().rev().copied().collect())
            }
            By::Character => {
                // Characters are found front to back and written back to
                // front.
                let mut out = vec![0u8; input.len()];
                let mut pos = 0;
                while let Some(rest) = input.get(pos..).filter(|r| !r.is_empty()) {
                    let len = char_len(rest).max(1);
                    let end = input.len() - pos;
                    if let (Some(from), Some(to)) =
                        (rest.get(..len), out.get_mut(end.saturating_sub(len)..end))
                    {
                        to.copy_from_slice(from);
                    }
                    pos += len;
                    ticker.tick(len)?;
                }
                Ok(out)
            }
            By::Line => {
                let mut out = Capped::new(cx.limit, input.len());
                for (i, line) in input.rsplit(|b| *b == b'\n').enumerate() {
                    if i > 0 {
                        out.push_byte(b'\n')?;
                    }
                    out.push(line)?;
                    ticker.tick(line.len() + 1)?;
                }
                Ok(out.into_inner())
            }
        }
    }
}
