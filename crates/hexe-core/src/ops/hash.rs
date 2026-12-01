//! `md5`, `sha1`, `sha256`, `sha512`: adapters over the Transmuter's digest
//! transforms (lowercase hex). One module for the four: they differ only in
//! the [`Transform`] they wrap.

use serde_json::Value;

use crate::transmuter::Transform;

use super::adapter::{Split, TransformOp};
use super::{parse_args, ArgsError, NoArgs, OpGroup, OpSpec, Operation};

const KEYWORDS: &[&str] = &["hash", "digest"];

/// Registry entry for MD5.
pub(super) const MD5: OpSpec = OpSpec {
    id: "md5",
    title: "MD5",
    group: OpGroup::Hashing,
    keywords: KEYWORDS,
    args: &[],
    build: |a| build("md5", Transform::Md5, a),
    summary: None,
};

/// Registry entry for SHA-1.
pub(super) const SHA1: OpSpec = OpSpec {
    id: "sha1",
    title: "SHA-1",
    group: OpGroup::Hashing,
    keywords: KEYWORDS,
    args: &[],
    build: |a| build("sha1", Transform::Sha1, a),
    summary: None,
};

/// Registry entry for SHA-256.
pub(super) const SHA256: OpSpec = OpSpec {
    id: "sha256",
    title: "SHA-256",
    group: OpGroup::Hashing,
    keywords: KEYWORDS,
    args: &[],
    build: |a| build("sha256", Transform::Sha256, a),
    summary: None,
};

/// Registry entry for SHA-512.
pub(super) const SHA512: OpSpec = OpSpec {
    id: "sha512",
    title: "SHA-512",
    group: OpGroup::Hashing,
    keywords: KEYWORDS,
    args: &[],
    build: |a| build("sha512", Transform::Sha512, a),
    summary: None,
};

/// The adapter for a digest transform.
pub(super) fn op(id: &'static str, transform: Transform) -> TransformOp {
    TransformOp::new(id, transform, Split::No)
}

fn build(
    id: &'static str,
    transform: Transform,
    args: &Value,
) -> Result<Box<dyn Operation>, ArgsError> {
    let NoArgs {} = parse_args(&[], args)?;
    Ok(Box::new(op(id, transform)))
}
