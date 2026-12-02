//! `json-beautify`: one member per line, indented (see `json_fmt`), with
//! CyberChef's indent string and key sorting as arguments.

use serde_json::Value;

use super::common::{flag, indent, typed};
use super::json_fmt::{reformat_with, Layout};
use crate::ops::{ArgKind, ArgSpec, ArgsError, Choice, OpError, OpGroup, OpSpec, Operation};

/// Longest custom indent (JavaScript's `JSON.stringify` uses at most ten
/// characters of its indent string).
const MAX_INDENT: usize = 10;

const ARGS: &[ArgSpec] = &[
    ArgSpec {
        key: "indent",
        label: "Indent",
        help: "What one level of nesting is indented by",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice {
            choices: &[
                Choice {
                    value: "2",
                    label: "2 spaces",
                },
                Choice {
                    value: "4",
                    label: "4 spaces",
                },
                Choice {
                    value: "tab",
                    label: "Tab",
                },
            ],
            default: "2",
        },
    },
    ArgSpec {
        label: "Custom indent",
        ..indent(
            "custom_indent",
            "Indent string (up to 10 bytes); replaces the indent choice",
            MAX_INDENT,
            "",
        )
    },
    flag(
        "sort_keys",
        "Sort object keys",
        "Order each object's members by key (UTF-16 code units)",
        false,
    ),
];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "json-beautify",
    help: "Indent JSON",
    description: "Reformats strict RFC 8259 JSON with 2 spaces, 4 spaces, tabs or a custom indent string (CyberChef's \"Indent string\"; its default is 4 spaces); strings and numbers are kept verbatim, so key order, duplicate keys and big numbers survive. Sort object keys orders each object's members by key compared as UTF-16 code units, as JavaScript does; duplicate keys stay, in input order (CyberChef keeps the last value only and lists integer-like keys first). An empty input gives an empty output; invalid UTF-8 inside a string is a syntax error with its offset. CyberChef also reads JSON5 (comments, single quotes); this does not.",
    title: "JSON beautify",
    group: OpGroup::Formats,
    names: &["JSON Beautify"],
    keywords: &["pretty", "format", "indent", "prettify", "sort"],
    args: ARGS,
    build,
    summary: None,
};

/// A built `json-beautify`.
#[derive(Debug, Clone)]
struct Beautify {
    unit: Vec<u8>,
    sort_keys: bool,
}

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(ARGS, args)?;
    let custom = args.bytes("custom_indent");
    let unit = if custom.is_empty() {
        match args.choice("indent") {
            "4" => b"    ".to_vec(),
            "tab" => b"\t".to_vec(),
            _ => b"  ".to_vec(),
        }
    } else {
        custom.to_vec()
    };
    Ok(Box::new(Beautify {
        unit,
        sort_keys: args.flag("sort_keys"),
    }))
}

impl Operation for Beautify {
    fn id(&self) -> &'static str {
        SPEC.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        // CyberChef: an empty input is an empty output, not an error.
        if input.is_empty() {
            return Ok(Vec::new());
        }
        reformat_with(input, Layout::Pretty(&self.unit), self.sort_keys, limit)
    }
}
