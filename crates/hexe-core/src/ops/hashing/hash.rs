//! `md5`, `sha1`, `sha256`, `sha512`: adapters over the Transmuter's digest
//! transforms (lowercase hex). One module for the four: they differ only in
//! the [`Transform`] they wrap.

use serde_json::Value;

use crate::transmuter::Transform;

use crate::ops::adapter::{Split, TransformOp};
use crate::ops::{parse_args, ArgsError, NoArgs, OpGroup, OpSpec, Operation};

const KEYWORDS: &[&str] = &["hash", "digest"];

/// Registry entry for MD5.
pub(super) const MD5: OpSpec = OpSpec {
    id: "md5",
    help: "MD5 digest as hex",
    description: "The MD5 digest of the input (RFC 1321) as 32 lower-case hex digits.",
    title: "MD5",
    group: OpGroup::Hashing,
    names: &[],
    keywords: KEYWORDS,
    args: &[],
    build: |a| build("md5", Transform::Md5, a),
    summary: None,
};

/// Registry entry for SHA-1.
pub(super) const SHA1: OpSpec = OpSpec {
    id: "sha1",
    help: "SHA-1 digest as hex",
    description: "The SHA-1 digest of the input (FIPS 180-4) as 40 lower-case hex digits.",
    title: "SHA-1",
    group: OpGroup::Hashing,
    names: &[],
    keywords: KEYWORDS,
    args: &[],
    build: |a| build("sha1", Transform::Sha1, a),
    summary: None,
};

/// Registry entry for SHA-256.
pub(super) const SHA256: OpSpec = OpSpec {
    id: "sha256",
    help: "SHA-256 digest as hex",
    description: "The SHA-256 digest of the input (FIPS 180-4) as 64 lower-case hex digits.",
    title: "SHA-256",
    group: OpGroup::Hashing,
    names: &[],
    keywords: KEYWORDS,
    args: &[],
    build: |a| build("sha256", Transform::Sha256, a),
    summary: None,
};

/// Registry entry for SHA-512.
pub(super) const SHA512: OpSpec = OpSpec {
    id: "sha512",
    help: "SHA-512 digest as hex",
    description: "The SHA-512 digest of the input (FIPS 180-4) as 128 lower-case hex digits.",
    title: "SHA-512",
    group: OpGroup::Hashing,
    names: &[],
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
