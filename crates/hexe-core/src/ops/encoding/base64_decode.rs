//! `base64-decode`: adapter over [`Transform::Base64Decode`] (either
//! alphabet, whitespace and missing padding tolerated, any other byte an
//! error). With `strict` off, bytes outside the alphabets are dropped first,
//! which is what CyberChef's "From Base64" does by default.

use serde_json::Value;

use crate::transmuter::Transform;

use crate::ops::adapter::{Split, TransformOp};
use crate::ops::{ArgSpec, ArgsError, OpCx, OpError, OpGroup, OpSpec, Operation};

use super::common::{check_out, flag, impl_operation, typed};

const ARGS: &[ArgSpec] = &[flag(
    "strict",
    "Strict",
    "Fail on a byte outside the alphabet; off: such bytes are removed first",
    true,
)];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "base64-decode",
    help: "Decode Base64 to bytes",
    description:
        "Decodes RFC 4648 Base64 in the standard or the URL-safe alphabet; padding is optional and ASCII whitespace is skipped. Any other byte (so any non-UTF-8 byte) fails with its offset, or with strict off is removed before decoding, as is a lone last character that holds no whole byte.",
    title: "Base64 decode",
    group: OpGroup::Encoding,
    names: &["From Base64"],
    keywords: &["b64", "atob", "btoa"],
    args: ARGS,
    build,
    summary: None,
};

/// The adapter (strict, the default).
pub(super) fn op() -> TransformOp {
    TransformOp::new(SPEC.id, Transform::Base64Decode, Split::No)
}

/// `base64-decode` with `strict` off.
#[derive(Debug, Clone, Copy)]
struct Lenient;

impl Lenient {
    fn go(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let mut kept: Vec<u8> = input
            .iter()
            .copied()
            .filter(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'-' | b'_'))
            .collect();
        // One character over a multiple of four carries six bits: no byte.
        if kept.len() % 4 == 1 {
            kept.pop();
        }
        cx.check()?;
        let out = Transform::Base64Decode.apply(&kept)?;
        check_out(out, cx)
    }
}

impl_operation!(Lenient, SPEC);

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(ARGS, args)?;
    Ok(if args.flag("strict") {
        Box::new(op())
    } else {
        Box::new(Lenient)
    })
}
