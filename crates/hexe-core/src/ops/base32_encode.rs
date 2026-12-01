//! `base32-encode`: adapter over [`Transform::Base32Encode`] (RFC 4648 §6
//! alphabet, `=` padding).

use serde_json::Value;

use crate::transmuter::Transform;

use super::adapter::{Split, TransformOp};
use super::{parse_args, ArgsError, NoArgs, OpGroup, OpSpec, Operation};

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "base32-encode",
    title: "Base32 encode",
    group: OpGroup::Encoding,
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
