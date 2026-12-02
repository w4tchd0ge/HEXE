//! `split`: replace one delimiter with another.
//!
//! The input is split on the split delimiter (as bytes, left to right, no
//! overlaps) and the sections are joined with the join delimiter. An empty
//! split delimiter separates every character.

use serde_json::Value;

use super::lines::{delimiter_arg, slice, Splitter, Ticker, DELIMITER_HELP};
use crate::ops::{ArgSpec, Args, ArgsError, Capped, OpCx, OpError, OpGroup, OpSpec, Operation};

const ARGS: &[ArgSpec] = &[
    delimiter_arg("split", "Split delimiter", DELIMITER_HELP, ","),
    delimiter_arg(
        "join",
        "Join delimiter",
        "Bytes written between two sections (\\n \\r \\t \\0 \\\\ \\xNN are escapes); may be empty.",
        "\\n",
    ),
];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "split",
    title: "Split",
    group: OpGroup::Text,
    help: "Split on one delimiter, join with another",
    description: "Splits the input into sections around the split delimiter and joins them with the join delimiter (by default a comma becomes a line feed). An empty split delimiter separates every character. Splitting is on bytes and nothing is decoded: input that is not valid UTF-8 passes through, each stray byte being a character of its own.",
    names: &[],
    keywords: &["delimiter", "separate", "join", "lines", "csv"],
    args: ARGS,
    build,
    summary: None,
};

/// A built `split`.
#[derive(Debug, Clone)]
struct Split {
    splitter: Splitter,
    join: Vec<u8>,
}

fn build(raw: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = Args::parse(ARGS, raw)?;
    Ok(Box::new(Split {
        splitter: Splitter::new(args.bytes("split")),
        join: args.bytes("join").to_vec(),
    }))
}

impl Operation for Split {
    fn id(&self) -> &str {
        SPEC.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let mut out = Capped::new(cx.limit, input.len());
        let mut ticker = Ticker::new(cx);
        for (i, range) in self.splitter.items(input).enumerate() {
            if i > 0 {
                out.push(&self.join)?;
            }
            out.push(slice(input, &range))?;
            ticker.tick(range.len() + self.join.len() + 1)?;
        }
        Ok(out.into_inner())
    }
}
