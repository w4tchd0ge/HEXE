//! `count-occurrences`: how many times a string or a regular expression
//! occurs in the input, as a decimal number.
//!
//! Occurrences are counted left to right and never overlap (`aa` occurs
//! once in `aaa`). A regular expression ignores case, as CyberChef's does;
//! `(?-i)` at its start makes it exact. A simple or extended string is
//! matched as bytes, case and all. An empty search counts 0.

use serde_json::Value;

use super::pattern::{Matcher, REGEX, REGEX_EXTENDED_OR_SIMPLE};
use crate::ops::{
    check_len, ArgKind, ArgSpec, Args, ArgsError, Cost, OpCx, OpError, OpGroup, OpSpec, Operation,
    MAX_PATTERN,
};

const ARGS: &[ArgSpec] = &[ArgSpec {
    key: "search",
    label: "Search string",
    help: "A regular expression (ignores case; no look-around, no back-references), a string with \\n \\t \\xNN escapes, or a simple string.",
    secret: false,
    required: false,
    random_len: None,
    kind: ArgKind::Toggle {
        options: REGEX_EXTENDED_OR_SIMPLE,
        default_option: REGEX,
        max: MAX_PATTERN,
        default: "",
    },
}];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "count-occurrences",
    title: "Count occurrences",
    group: OpGroup::Text,
    help: "Count how often a string or regex occurs",
    description: "Counts the non-overlapping occurrences of the search in the input and gives the number as decimal text. The search is a regular expression that ignores case (linear-time dialect: no look-around, no back-references; an unsupported pattern is refused with its position; (?-i) makes it case sensitive), an extended string with the escapes \\n \\r \\t \\0 \\\\ \\xNN, or a simple string. Strings are matched as bytes, so they are also found in input that is not valid UTF-8; a regular expression matches UTF-8 text and reaches other bytes only with (?-u:\\xNN). An empty search gives 0.",
    names: &[],
    keywords: &["count", "matches", "frequency", "regex", "number"],
    args: ARGS,
    build,
    summary: None,
};

/// A built `count-occurrences`.
#[derive(Debug, Clone)]
struct CountOccurrences {
    matcher: Matcher,
}

fn build(raw: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = Args::parse(ARGS, raw)?;
    let (option, text) = args.toggle("search");
    Ok(Box::new(CountOccurrences {
        matcher: Matcher::build("search", option, text, true)?,
    }))
}

impl Operation for CountOccurrences {
    fn id(&self) -> &str {
        SPEC.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        cx.check()?;
        let count = self.matcher.count(input, cx)?;
        check_len(count.to_string().into_bytes(), cx.limit)
    }

    fn cost(&self, input_len: usize) -> Cost {
        self.matcher.cost(input_len)
    }
}
