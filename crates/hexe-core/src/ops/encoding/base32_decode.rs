//! `base32-decode`: adapter over [`Transform::Base32Decode`] (either case,
//! whitespace and missing padding tolerated).

use serde_json::Value;

use crate::transmuter::Transform;

use crate::ops::adapter::{Split, TransformOp};
use crate::ops::{parse_args, ArgsError, NoArgs, OpGroup, OpSpec, Operation};

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "base32-decode",
    help: "Decode Base32 to bytes",
    description: "Decodes RFC 4648 Base32 in either case; padding is optional.",
    title: "Base32 decode",
    group: OpGroup::Encoding,
    names: &["From Base32"],
    keywords: &["b32", "rfc4648"],
    args: &[],
    build,
    summary: None,
};

/// The adapter.
pub(super) fn op() -> TransformOp {
    TransformOp::new(SPEC.id, Transform::Base32Decode, Split::No)
}

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let NoArgs {} = parse_args(SPEC.args, args)?;
    Ok(Box::new(op()))
}
