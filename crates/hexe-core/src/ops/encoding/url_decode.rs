//! `url-decode`: adapter over [`Transform::UrlDecode`].

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::transmuter::Transform;

use crate::ops::adapter::{Split, TransformOp};
use crate::ops::{parse_args, ArgKind, ArgSpec, ArgsError, OpGroup, OpSpec, Operation};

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
        help: "Read + as a space, as an HTML form submits it",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bool { default: false },
    },
    ArgSpec {
        key: "strict",
        label: "Strict",
        help: "Refuse a % that does not start a valid %XX escape, with its offset; off leaves it as it is",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bool { default: false },
    },
];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "url-decode",
    help: "Decode percent-encoding",
    description: "Decodes %XX escapes; optionally + as a space (form encoding) and strict refusal of malformed escapes.",
    title: "URL decode",
    group: OpGroup::Encoding,
    names: &["URL Decode"],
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
