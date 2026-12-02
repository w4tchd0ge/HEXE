//! `head`: the first n items (lines by default) of the input; with a
//! negative n, all but the last |n|.
//!
//! The result is always one stretch of the input, cut at a delimiter: no
//! byte inside it is changed.

use std::ops::Range;

use serde_json::Value;

use super::lines::{delimiter_arg, Splitter, Ticker, DELIMITER_HELP};
use crate::ops::{
    check_len, ArgKind, ArgSpec, Args, ArgsError, Cost, OpCx, OpError, OpGroup, OpSpec, Operation,
};

/// Largest |n| of Head and Tail.
pub(super) const MAX_NUMBER: i64 = 1_000_000_000;

/// The Number argument of Head and Tail.
pub(super) const fn number_arg(help: &'static str) -> ArgSpec<'static> {
    ArgSpec {
        key: "number",
        label: "Number",
        help,
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Int {
            min: -MAX_NUMBER,
            max: MAX_NUMBER,
            default: 10,
        },
    }
}

const ARGS: &[ArgSpec] = &[
    delimiter_arg("delimiter", "Delimiter", DELIMITER_HELP, "\\n"),
    number_arg("How many items to keep from the start; negative: all but that many at the end."),
];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "head",
    title: "Head",
    group: OpGroup::Text,
    help: "Keep the first n lines or items",
    description: "Like the UNIX head utility: keeps the first n items of the input split on the delimiter (lines by default; with a comma, fields). A negative n keeps all but the last |n| items. The result is a stretch of the input cut at a delimiter, so its bytes are unchanged whether or not they are valid UTF-8.",
    names: &[],
    keywords: &["first", "lines", "top", "truncate", "limit"],
    args: ARGS,
    build,
    summary: None,
};

/// A built `head`.
#[derive(Debug, Clone)]
struct Head {
    splitter: Splitter,
    number: i64,
}

fn build(raw: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = Args::parse(ARGS, raw)?;
    Ok(Box::new(Head {
        splitter: Splitter::new(args.bytes("delimiter")),
        number: args.int("number"),
    }))
}

/// Number of items of `input`, checking for cancellation on the way.
pub(super) fn count_items(
    splitter: &Splitter,
    input: &[u8],
    cx: &OpCx<'_>,
) -> Result<usize, OpError> {
    let mut ticker = Ticker::new(cx);
    let mut n = 0usize;
    for r in splitter.items(input) {
        ticker.tick(r.len() + 1)?;
        n += 1;
    }
    Ok(n)
}

/// The byte range of item `index` (0-based), or `None` when `input` has
/// fewer items.
pub(super) fn item_at(
    splitter: &Splitter,
    input: &[u8],
    index: usize,
    cx: &OpCx<'_>,
) -> Result<Option<Range<usize>>, OpError> {
    let mut ticker = Ticker::new(cx);
    for (i, r) in splitter.items(input).enumerate() {
        ticker.tick(r.len() + 1)?;
        if i == index {
            return Ok(Some(r));
        }
    }
    Ok(None)
}

/// `|n|` as a count of items.
pub(super) fn magnitude(n: i64) -> usize {
    usize::try_from(n.unsigned_abs()).unwrap_or(usize::MAX)
}

impl Operation for Head {
    fn id(&self) -> &str {
        SPEC.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        cx.check()?;
        let keep = if self.number >= 0 {
            magnitude(self.number)
        } else {
            count_items(&self.splitter, input, cx)?.saturating_sub(magnitude(self.number))
        };
        let Some(last) = keep.checked_sub(1) else {
            return Ok(Vec::new());
        };
        // The kept items end where item `keep` ends (or the input does).
        let end = item_at(&self.splitter, input, last, cx)?.map_or(input.len(), |r| r.end);
        check_len(input.get(..end).unwrap_or(input).to_vec(), cx.limit)
    }

    fn cost(&self, input_len: usize) -> Cost {
        // Up to two passes over the input.
        Cost {
            work: Cost::linear(input_len).work.saturating_mul(2),
            memory: 0,
        }
    }
}
