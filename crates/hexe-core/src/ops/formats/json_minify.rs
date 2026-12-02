//! `json-minify`: every insignificant whitespace removed (see `json_fmt`).

use serde_json::Value;

use super::json_fmt::{reformat_with, Layout};
use crate::ops::{parse_args, ArgsError, NoArgs, OpError, OpGroup, OpSpec, Operation};

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "json-minify",
    help: "Remove whitespace from JSON",
    description: "Reformats strict RFC 8259 JSON without insignificant whitespace; strings and numbers are kept verbatim (CyberChef re-serialises them, so 1.0 becomes 1 there). An empty input gives an empty output; invalid UTF-8 inside a string is a syntax error with its offset.",
    title: "JSON minify",
    group: OpGroup::Formats,
    names: &["JSON Minify"],
    keywords: &["compact", "format"],
    args: &[],
    build,
    summary: None,
};

/// A built `json-minify`.
#[derive(Debug, Clone, Copy)]
struct Minify;

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let NoArgs {} = parse_args(SPEC.args, args)?;
    Ok(Box::new(Minify))
}

impl Operation for Minify {
    fn id(&self) -> &'static str {
        SPEC.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        // CyberChef: an empty input is an empty output, not an error.
        if input.is_empty() {
            return Ok(Vec::new());
        }
        reformat_with(input, Layout::Minify, false, limit)
    }
}
