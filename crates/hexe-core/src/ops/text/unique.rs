//! `unique`: drop the items (lines by default) that already occurred.
//!
//! Items are compared as bytes. The first occurrence of each item is kept,
//! in input order; with Display count each kept item is written as
//! `<count> <item>`.

use std::collections::HashMap;

use serde_json::Value;

use super::lines::{delimiter_arg, flag, slice, wide, Splitter, Ticker, DELIMITER_HELP};
use crate::ops::{
    ArgSpec, Args, ArgsError, Capped, Cost, OpCx, OpError, OpGroup, OpSpec, Operation,
};

/// Most distinct items.
pub(super) const MAX_DISTINCT: usize = 1_000_000;
/// Bytes held per distinct item: its slice and count in the list, and its
/// entry in the index (with the table's spare room).
const BYTES_PER_ITEM: u64 = 96;

const ARGS: &[ArgSpec] = &[
    delimiter_arg("delimiter", "Delimiter", DELIMITER_HELP, "\\n"),
    flag(
        "display_count",
        "Display count",
        "Write each item as its number of occurrences, a space, the item, in input order.",
        false,
    ),
];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "unique",
    title: "Unique",
    group: OpGroup::Text,
    help: "Remove duplicate lines or items",
    description: "Splits the input on the delimiter and keeps the first occurrence of each item, in input order, joined with the delimiter again. With Display count each item is written as its number of occurrences, a space and the item, still in input order (CyberChef lists items that look like integers first, in numeric order: a quirk of JavaScript objects that HEXE does not copy). Items are compared as bytes and never decoded, so input that is not valid UTF-8 passes through as it is. At most 1,000,000 distinct items.",
    names: &[],
    keywords: &["uniq", "duplicates", "dedupe", "distinct", "count"],
    args: ARGS,
    build,
    summary: None,
};

/// A built `unique`.
#[derive(Debug, Clone)]
pub(super) struct Unique {
    splitter: Splitter,
    display_count: bool,
    /// Most distinct items taken ([`MAX_DISTINCT`]; tests lower it).
    pub(super) max_distinct: usize,
}

fn build(raw: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    build_unique(raw).map(|op| Box::new(op) as Box<dyn Operation>)
}

/// Builds the operation itself (tests lower its cap).
pub(super) fn build_unique(raw: &Value) -> Result<Unique, ArgsError> {
    let args = Args::parse(ARGS, raw)?;
    Ok(Unique {
        splitter: Splitter::new(args.bytes("delimiter")),
        display_count: args.flag("display_count"),
        max_distinct: MAX_DISTINCT,
    })
}

impl Operation for Unique {
    fn id(&self) -> &str {
        SPEC.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let mut ticker = Ticker::new(cx);
        // The distinct items in input order with their counts; `index` maps
        // an item to its place there (only looked up, never iterated, so the
        // result does not depend on the hasher).
        let mut kept: Vec<(&[u8], u64)> = Vec::new();
        let mut index: HashMap<&[u8], usize> = HashMap::new();
        for range in self.splitter.items(input) {
            let item = slice(input, &range);
            ticker.tick(item.len() + 1)?;
            if let Some(count) = index.get(item).and_then(|at| kept.get_mut(*at)) {
                count.1 = count.1.saturating_add(1);
                continue;
            }
            if kept.len() >= self.max_distinct {
                return Err(OpError::Refused(format!(
                    "more than {} distinct items",
                    self.max_distinct
                )));
            }
            index.insert(item, kept.len());
            kept.push((item, 1));
        }
        let mut out = Capped::new(cx.limit, input.len());
        for (i, (item, count)) in kept.iter().enumerate() {
            if i > 0 {
                out.push(self.splitter.delimiter())?;
            }
            if self.display_count {
                out.push(count.to_string().as_bytes())?;
                out.push_byte(b' ')?;
            }
            out.push(item)?;
            ticker.tick(item.len() + 1)?;
        }
        Ok(out.into_inner())
    }

    fn cost(&self, input_len: usize) -> Cost {
        let items = self.splitter.max_items(input_len).min(self.max_distinct);
        Cost {
            // Every item is hashed and looked up.
            work: Cost::linear(input_len).work.saturating_mul(2),
            memory: wide(items).saturating_mul(BYTES_PER_ITEM),
        }
    }
}
