//! `url-encode`: adapter over [`Transform::UrlEncode`].

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::transmuter::{Transform, UrlEncodeMode};

use super::adapter::{Split, TransformOp};
use super::{parse_args, ArgKind, ArgSpec, ArgsError, Choice, OpGroup, OpSpec, Operation};

/// Arguments of `url-encode`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Args {
    mode: UrlEncodeMode,
}

impl Default for Args {
    fn default() -> Self {
        Self {
            mode: UrlEncodeMode::KeyChars,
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
                value: "non_unreserved",
                label: "All but unreserved",
            },
            Choice {
                value: "all_chars",
                label: "Every byte",
            },
        ],
        default: "key_chars",
    },
}];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "url-encode",
    title: "URL encode",
    group: OpGroup::Encoding,
    keywords: &["percent"],
    args: ARGS,
    build,
    summary: None,
};

/// The adapter for these arguments.
pub(super) fn op(args: &Args) -> TransformOp {
    TransformOp::new(
        SPEC.id,
        Transform::UrlEncode { mode: args.mode },
        Split::Byte,
    )
}

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args: Args = parse_args(ARGS, args)?;
    Ok(Box::new(op(&args)))
}
