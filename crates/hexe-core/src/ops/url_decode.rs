//! `url-decode`: adapter over [`Transform::UrlDecode`].

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::transmuter::Transform;

use super::adapter::{Split, TransformOp};
use super::{parse_args, ArgKind, ArgSpec, ArgsError, OpGroup, OpSpec, Operation};

/// Arguments of `url-decode`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Args {
    form: bool,
    strict: bool,
}

const ARGS: &[ArgSpec] = &[
    ArgSpec {
        key: "form",
        label: "Form (+ is a space)",
        kind: ArgKind::Bool { default: false },
    },
    ArgSpec {
        key: "strict",
        label: "Strict",
        kind: ArgKind::Bool { default: false },
    },
];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "url-decode",
    title: "URL decode",
    group: OpGroup::Encoding,
    keywords: &["percent"],
    args: ARGS,
    build,
    summary: None,
};

/// The adapter for these arguments (decoding never grows the input).
pub(super) fn op(args: &Args) -> TransformOp {
    let transform = Transform::UrlDecode {
        strict: args.strict,
        form: args.form,
    };
    TransformOp::new(SPEC.id, transform, Split::No)
}

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args: Args = parse_args(ARGS, args)?;
    Ok(Box::new(op(&args)))
}
