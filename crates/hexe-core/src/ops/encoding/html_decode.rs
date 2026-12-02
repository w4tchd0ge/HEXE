//! `html-decode`: adapter over [`Transform::HtmlDecode`] (named and numeric
//! entities, one level).

use serde_json::Value;

use crate::transmuter::Transform;

use crate::ops::adapter::{Split, TransformOp};
use crate::ops::{parse_args, ArgsError, NoArgs, OpGroup, OpSpec, Operation};

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "html-decode",
    help: "Decode HTML entities",
    description: "Decodes named, decimal and hexadecimal HTML entities.",
    title: "HTML decode",
    group: OpGroup::Encoding,
    names: &["From HTML Entity"],
    keywords: &["entity", "entities"],
    args: &[],
    build,
    summary: None,
};

/// The adapter (an entity never decodes to more bytes than it spells).
pub(super) fn op() -> TransformOp {
    TransformOp::new(SPEC.id, Transform::HtmlDecode, Split::No)
}

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let NoArgs {} = parse_args(SPEC.args, args)?;
    Ok(Box::new(op()))
}
