//! `json-minify`: every insignificant whitespace removed (see `json_fmt`).

use serde_json::Value;

use super::json_fmt::{reformat, Layout};
use super::{parse_args, ArgsError, NoArgs, OpError, OpGroup, OpSpec, Operation};

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "json-minify",
    title: "JSON minify",
    group: OpGroup::Formats,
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
        reformat(input, Layout::Minify, limit)
    }
}
