//! `base32-encode`: adapter over [`Transform::Base32Encode`] (RFC 4648 §6
//! alphabet, `=` padding).

use serde_json::Value;

use crate::transmuter::Transform;

use crate::ops::adapter::{Split, TransformOp};
use crate::ops::{parse_args, ArgsError, NoArgs, OpGroup, OpSpec, Operation};

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "base32-encode",
    help: "Encode bytes as Base32",
    description: "RFC 4648 Base32, upper case, padded with =.",
    title: "Base32 encode",
    group: OpGroup::Encoding,
    names: &["To Base32"],
    keywords: &["b32", "rfc4648"],
    args: &[],
    build,
    summary: None,
};

/// The adapter.
pub(super) fn op() -> TransformOp {
    TransformOp::new(SPEC.id, Transform::Base32Encode, Split::Quintet)
}

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let NoArgs {} = parse_args(SPEC.args, args)?;
    Ok(Box::new(op()))
}
