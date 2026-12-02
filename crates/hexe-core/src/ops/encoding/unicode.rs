//! `unicode-escape`, `unicode-unescape`: adapters over the Transmuter's
//! `\uXXXX` transforms ([`Transform::UnicodeEscape`],
//! [`Transform::UnicodeUnescape`]).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::transmuter::{Transform, UnicodeEscapeMode};

use crate::ops::adapter::{Split, TransformOp};
use crate::ops::{
    parse_args, ArgKind, ArgSpec, ArgsError, Choice, NoArgs, OpGroup, OpSpec, Operation,
};

/// Arguments of `unicode-escape`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Args {
    mode: UnicodeEscapeMode,
}

impl Default for Args {
    fn default() -> Self {
        Self {
            mode: UnicodeEscapeMode::NonAscii,
        }
    }
}

const ARGS: &[ArgSpec] = &[ArgSpec {
    key: "mode",
    label: "Escape",
    help: "Escape only the characters outside ASCII, or every character, as \\uXXXX",
    secret: false,
    required: false,
    random_len: None,
    kind: ArgKind::Choice {
        choices: &[
            Choice {
                value: "non_ascii",
                label: "Non-ASCII",
            },
            Choice {
                value: "all_chars",
                label: "Every character",
            },
        ],
        default: "non_ascii",
    },
}];

/// Registry entry for escaping.
pub(super) const ESCAPE: OpSpec = OpSpec {
    id: "unicode-escape",
    help: "Escape characters as \\uXXXX",
    description: "Writes non-ASCII characters, or every character, as \\uXXXX escapes.",
    title: "Unicode escape",
    group: OpGroup::Encoding,
    names: &["Escape Unicode Characters"],
    keywords: &["\\u", "utf16", "javascript", "json"],
    args: ARGS,
    build: build_escape,
    summary: None,
};

/// Registry entry for unescaping.
pub(super) const UNESCAPE: OpSpec = OpSpec {
    id: "unicode-unescape",
    help: "Decode \\uXXXX escapes",
    description: "Decodes \\uXXXX escapes back to UTF-8 text.",
    title: "Unicode unescape",
    group: OpGroup::Encoding,
    names: &["Unescape Unicode Characters"],
    keywords: &["\\u", "utf16", "javascript", "json"],
    args: &[],
    build: build_unescape,
    summary: None,
};

/// The escaping adapter for these arguments (escapes never span a UTF-8
/// sequence start, so the input can be split there).
pub(super) fn escape_op(args: &Args) -> TransformOp {
    TransformOp::new(
        ESCAPE.id,
        Transform::UnicodeEscape { mode: args.mode },
        Split::Utf8,
    )
}

/// The unescaping adapter (an escape never decodes to more bytes than it
/// spells).
pub(super) fn unescape_op() -> TransformOp {
    TransformOp::new(UNESCAPE.id, Transform::UnicodeUnescape, Split::No)
}

fn build_escape(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args: Args = parse_args(ARGS, args)?;
    Ok(Box::new(escape_op(&args)))
}

fn build_unescape(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let NoArgs {} = parse_args(UNESCAPE.args, args)?;
    Ok(Box::new(unescape_op()))
}
