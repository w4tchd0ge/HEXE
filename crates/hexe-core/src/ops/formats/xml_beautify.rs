//! `xml-beautify`: one child per line, indented (see `xml_fmt`).

use serde_json::Value;

use super::common::{indent, typed};
use super::xml_fmt::{reformat, Mode};
use crate::ops::{ArgSpec, ArgsError, Cost, OpCx, OpError, OpGroup, OpSpec, Operation};

/// Longest indent unit, in bytes.
const MAX_INDENT: usize = 64;

const ARGS: &[ArgSpec] = &[indent(
    "indent",
    "What one level of nesting is indented by",
    MAX_INDENT,
    "\\t",
)];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "xml-beautify",
    help: "Indent XML, one child per line",
    description: "Puts each element, comment, processing instruction and DOCTYPE of an XML document on its own line, indented by the indent string (a tab by default, as CyberChef). Only whitespace between markup changes: an element that holds text or CDATA is copied as written, so mixed content keeps its exact bytes (CyberChef also breaks lines inside it). Entities are never expanded and the DTD is never read. Bytes need not be UTF-8. Nesting is capped at 256; a mismatched end tag is an error with its offset; an empty input gives an empty output.",
    title: "XML beautify",
    group: OpGroup::Formats,
    names: &["XML Beautify"],
    keywords: &["pretty", "format", "indent", "prettify"],
    args: ARGS,
    build,
    summary: None,
};

/// A built `xml-beautify`.
#[derive(Debug, Clone)]
struct Beautify {
    unit: Vec<u8>,
}

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(ARGS, args)?;
    Ok(Box::new(Beautify {
        unit: args.bytes("indent").to_vec(),
    }))
}

impl Operation for Beautify {
    fn id(&self) -> &'static str {
        SPEC.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        reformat(input, Mode::Beautify(&self.unit), cx)
    }

    fn cost(&self, input_len: usize) -> Cost {
        super::xml_fmt::cost(input_len)
    }
}
