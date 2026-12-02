//! `tail`: the last n items (lines by default) of the input; with a
//! negative n, everything after the first |n|.
//!
//! The result is always one stretch of the input, cut at a delimiter: no
//! byte inside it is changed.

use serde_json::Value;

use super::head::{count_items, item_at, magnitude, number_arg};
use super::lines::{delimiter_arg, Splitter, DELIMITER_HELP};
use crate::ops::{
    check_len, ArgSpec, Args, ArgsError, Cost, OpCx, OpError, OpGroup, OpSpec, Operation,
};

const ARGS: &[ArgSpec] = &[
    delimiter_arg("delimiter", "Delimiter", DELIMITER_HELP, "\\n"),
    number_arg("How many items to keep from the end; negative: all but that many at the start."),
];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "tail",
    title: "Tail",
    group: OpGroup::Text,
    help: "Keep the last n lines or items",
    description: "Like the UNIX tail utility: keeps the last n items of the input split on the delimiter (lines by default; with a comma, fields). A negative n keeps everything after the first |n| items. The result is a stretch of the input cut at a delimiter, so its bytes are unchanged whether or not they are valid UTF-8.",
    names: &[],
    keywords: &["last", "lines", "bottom", "end", "skip"],
    args: ARGS,
    build,
    summary: None,
};

/// A built `tail`.
#[derive(Debug, Clone)]
struct Tail {
    splitter: Splitter,
    number: i64,
}

fn build(raw: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = Args::parse(ARGS, raw)?;
    Ok(Box::new(Tail {
        splitter: Splitter::new(args.bytes("delimiter")),
        number: args.int("number"),
    }))
}

impl Operation for Tail {
    fn id(&self) -> &str {
        SPEC.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        cx.check()?;
        let skip = if self.number >= 0 {
            count_items(&self.splitter, input, cx)?.saturating_sub(magnitude(self.number))
        } else {
            magnitude(self.number)
        };
        // The kept items start where item `skip` starts; none are kept
        // when the input has no such item.
        let start = match skip {
            0 => 0,
            _ => match item_at(&self.splitter, input, skip, cx)? {
                Some(range) => range.start,
                None => return Ok(Vec::new()),
            },
        };
        check_len(input.get(start..).unwrap_or_default().to_vec(), cx.limit)
    }

    fn cost(&self, input_len: usize) -> Cost {
        // Up to two passes over the input.
        Cost {
            work: Cost::linear(input_len).work.saturating_mul(2),
            memory: 0,
        }
    }
}
