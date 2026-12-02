//! `filter`: keep the items (lines by default) that match a pattern, or
//! with Invert the ones that do not.
//!
//! The input is split on the delimiter as bytes, each item is tested on its
//! own (so `^` and `$` are the item's ends) and the kept items are joined
//! with the delimiter again. An empty pattern matches every item.

use serde_json::Value;

use super::lines::{delimiter_arg, flag, slice, Splitter, Ticker, DELIMITER_HELP};
use super::pattern::{Matcher, REGEX, REGEX_OR_SIMPLE};
use crate::ops::{
    ArgKind, ArgSpec, Args, ArgsError, Capped, Cost, OpCx, OpError, OpGroup, OpSpec, Operation,
    MAX_PATTERN,
};

const ARGS: &[ArgSpec] = &[
    delimiter_arg("delimiter", "Delimiter", DELIMITER_HELP, "\\n"),
    ArgSpec {
        key: "pattern",
        label: "Pattern",
        help: "A regular expression (no look-around, no back-references; (?i) ignores case), or a simple string.",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Toggle {
            options: REGEX_OR_SIMPLE,
            default_option: REGEX,
            max: MAX_PATTERN,
            default: "",
        },
    },
    flag(
        "invert",
        "Invert",
        "Keep the items that do not match.",
        false,
    ),
];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "filter",
    title: "Filter",
    group: OpGroup::Text,
    help: "Keep the items that match a pattern",
    description: "Splits the input on the delimiter and keeps the items that match the pattern (inverted: the ones that do not), joined with the delimiter again. The pattern is a regular expression in the linear-time dialect (no look-around, no back-references; an unsupported pattern is refused with its position) or a simple string. Splitting is on bytes; a regular expression matches UTF-8 text, so a byte that is not valid UTF-8 is only matched by (?-u:\\xNN), while a simple string matches bytes as they are.",
    names: &[],
    keywords: &["grep", "lines", "regex", "match", "select"],
    args: ARGS,
    build,
    summary: None,
};

/// A built `filter`.
#[derive(Debug, Clone)]
struct Filter {
    splitter: Splitter,
    matcher: Matcher,
    invert: bool,
}

fn build(raw: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = Args::parse(ARGS, raw)?;
    let (option, text) = args.toggle("pattern");
    Ok(Box::new(Filter {
        splitter: Splitter::new(args.bytes("delimiter")),
        matcher: Matcher::build("pattern", option, text, false)?,
        invert: args.flag("invert"),
    }))
}

impl Operation for Filter {
    fn id(&self) -> &str {
        SPEC.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let mut out = Capped::new(cx.limit, input.len());
        let mut ticker = Ticker::new(cx);
        let mut first = true;
        for range in self.splitter.items(input) {
            let item = slice(input, &range);
            ticker.tick(item.len() + 1)?;
            if self.matcher.is_match(item) == self.invert {
                continue;
            }
            if !first {
                out.push(self.splitter.delimiter())?;
            }
            out.push(item)?;
            first = false;
        }
        Ok(out.into_inner())
    }

    fn cost(&self, input_len: usize) -> Cost {
        self.matcher.cost(input_len)
    }
}
