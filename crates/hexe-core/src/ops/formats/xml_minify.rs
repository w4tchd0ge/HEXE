//! `xml-minify`: insignificant whitespace removed (see `xml_fmt`).

use serde_json::Value;

use super::common::{flag, typed};
use super::xml_fmt::{reformat, Mode};
use crate::ops::{ArgSpec, ArgsError, Cost, OpCx, OpError, OpGroup, OpSpec, Operation};

const ARGS: &[ArgSpec] = &[flag(
    "preserve_comments",
    "Preserve comments",
    "Keep <!-- … --> comments instead of removing them",
    false,
)];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "xml-minify",
    help: "Remove insignificant whitespace from XML",
    description: "Removes whitespace-only text between markup and collapses the whitespace inside tags (one space between attributes); comments are removed unless kept, as in CyberChef. An element that holds text or CDATA keeps its content as written, so whitespace that is data survives (CyberChef's minifier strips it there too). CDATA, processing instructions, the XML declaration and the DOCTYPE are kept byte for byte; entities are never expanded and the DTD is never read. Bytes need not be UTF-8. Nesting is capped at 256; a mismatched end tag is an error with its offset; an empty input gives an empty output.",
    title: "XML minify",
    group: OpGroup::Formats,
    names: &["XML Minify"],
    keywords: &["compact", "format", "whitespace"],
    args: ARGS,
    build,
    summary: None,
};

/// A built `xml-minify`.
#[derive(Debug, Clone, Copy)]
struct Minify {
    keep_comments: bool,
}

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(ARGS, args)?;
    Ok(Box::new(Minify {
        keep_comments: args.flag("preserve_comments"),
    }))
}

impl Operation for Minify {
    fn id(&self) -> &'static str {
        SPEC.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        reformat(
            input,
            Mode::Minify {
                keep_comments: self.keep_comments,
            },
            cx,
        )
    }

    fn cost(&self, input_len: usize) -> Cost {
        super::xml_fmt::cost(input_len)
    }
}
