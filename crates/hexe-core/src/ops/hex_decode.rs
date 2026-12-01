//! `hex-decode`: adapter over [`Transform::HexDecode`] (whitespace,
//! `:`/`,`/`-` separators and `0x`/`\x` prefixes tolerated).

use serde_json::Value;

use crate::transmuter::Transform;

use super::adapter::{Split, TransformOp};
use super::{parse_args, ArgsError, NoArgs, OpGroup, OpSpec, Operation};

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "hex-decode",
    title: "Hex decode",
    group: OpGroup::Encoding,
    keywords: &["base16"],
    args: &[],
    build,
    summary: None,
};

/// The adapter.
pub(super) fn op() -> TransformOp {
    TransformOp::new(SPEC.id, Transform::HexDecode, Split::No)
}

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let NoArgs {} = parse_args(SPEC.args, args)?;
    Ok(Box::new(op()))
}
