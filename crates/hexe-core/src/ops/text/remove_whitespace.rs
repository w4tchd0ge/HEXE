//! `remove-whitespace`: delete the chosen whitespace bytes (and, when
//! asked, full stops) from the input. Every other byte passes through.

use serde_json::Value;

use super::lines::{flag, CHECK_EVERY};
use crate::ops::{ArgSpec, Args, ArgsError, Capped, OpCx, OpError, OpGroup, OpSpec, Operation};

/// Each class: its argument key and the byte it removes.
const CLASSES: [(&str, u8); 6] = [
    ("spaces", b' '),
    ("carriage_returns", b'\r'),
    ("line_feeds", b'\n'),
    ("tabs", b'\t'),
    ("form_feeds", 0x0C),
    ("full_stops", b'.'),
];

const ARGS: &[ArgSpec] = &[
    flag("spaces", "Spaces", "Remove the space (0x20).", true),
    flag(
        "carriage_returns",
        "Carriage returns (\\r)",
        "Remove 0x0D.",
        true,
    ),
    flag("line_feeds", "Line feeds (\\n)", "Remove 0x0A.", true),
    flag("tabs", "Tabs", "Remove 0x09.", true),
    flag("form_feeds", "Form feeds (\\f)", "Remove 0x0C.", true),
    flag(
        "full_stops",
        "Full stops",
        "Remove the full stop, which hex dumps print for unprintable bytes.",
        false,
    ),
];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "remove-whitespace",
    title: "Remove whitespace",
    group: OpGroup::Text,
    help: "Delete spaces, line breaks, tabs, form feeds",
    description: "Removes the chosen bytes from the input: spaces, carriage returns, line feeds, tabs and form feeds by default, and full stops when asked (hex dumps print them for unprintable bytes). Only these single ASCII bytes are removed; other Unicode spaces and every other byte, valid UTF-8 or not, pass through.",
    names: &[],
    keywords: &["strip", "trim", "spaces", "newlines", "tabs", "blank"],
    args: ARGS,
    build,
    summary: None,
};

/// A built `remove-whitespace`.
#[derive(Debug, Clone)]
struct RemoveWhitespace {
    /// The bytes that are removed.
    remove: Vec<u8>,
}

fn build(raw: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = Args::parse(ARGS, raw)?;
    Ok(Box::new(RemoveWhitespace {
        remove: CLASSES
            .iter()
            .filter(|(key, _)| args.flag(key))
            .map(|(_, byte)| *byte)
            .collect(),
    }))
}

/// `input` without the bytes in `remove`, within the run's cap.
pub(super) fn without(input: &[u8], remove: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
    let mut out = Capped::new(cx.limit, input.len());
    for chunk in input.chunks(CHECK_EVERY) {
        cx.check()?;
        // Kept stretches are copied whole.
        for kept in chunk.split(|b| remove.contains(b)) {
            out.push(kept)?;
        }
    }
    Ok(out.into_inner())
}

impl Operation for RemoveWhitespace {
    fn id(&self) -> &str {
        SPEC.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        without(input, &self.remove, cx)
    }
}
