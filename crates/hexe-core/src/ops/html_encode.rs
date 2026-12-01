//! `html-encode`: adapter over [`Transform::HtmlEncode`].

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::transmuter::{HtmlEncodeMode, Transform};

use super::adapter::{Split, TransformOp};
use super::{parse_args, ArgKind, ArgSpec, ArgsError, Choice, OpGroup, OpSpec, Operation};

/// Arguments of `html-encode`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Args {
    mode: HtmlEncodeMode,
}

impl Default for Args {
    fn default() -> Self {
        Self {
            mode: HtmlEncodeMode::KeyChars,
        }
    }
}

const ARGS: &[ArgSpec] = &[ArgSpec {
    key: "mode",
    label: "Encode",
    kind: ArgKind::Choice {
        choices: &[
            Choice {
                value: "key_chars",
                label: "Key characters",
            },
            Choice {
                value: "non_ascii",
                label: "Key + non-ASCII",
            },
            Choice {
                value: "all_chars",
                label: "Every character",
            },
        ],
        default: "key_chars",
    },
}];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "html-encode",
    title: "HTML encode",
    group: OpGroup::Encoding,
    keywords: &["entity", "entities"],
    args: ARGS,
    build,
    summary: None,
};

/// The adapter for these arguments.
pub(super) fn op(args: &Args) -> TransformOp {
    TransformOp::new(
        SPEC.id,
        Transform::HtmlEncode { mode: args.mode },
        Split::Utf8,
    )
}

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args: Args = parse_args(ARGS, args)?;
    Ok(Box::new(op(&args)))
}
