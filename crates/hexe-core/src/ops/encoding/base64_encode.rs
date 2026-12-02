//! `base64-encode`: adapter over [`Transform::Base64Encode`] (alphabet ×
//! padding → the four Transmuter variants).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::transmuter::{Base64Variant, Transform};

use crate::ops::adapter::{Split, TransformOp};
use crate::ops::{parse_args, ArgKind, ArgSpec, ArgsError, Choice, OpGroup, OpSpec, Operation};

/// Base64 alphabet.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Alphabet {
    /// RFC 4648 §4.
    #[default]
    Standard,
    /// RFC 4648 §5.
    UrlSafe,
}

/// Arguments of `base64-encode`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Args {
    alphabet: Alphabet,
    padding: bool,
}

impl Default for Args {
    fn default() -> Self {
        Self {
            alphabet: Alphabet::Standard,
            padding: true,
        }
    }
}

const ARGS: &[ArgSpec] = &[
    ArgSpec {
        key: "alphabet",
        label: "Alphabet",
        help: "Standard (+ and /) or URL-safe (- and _, RFC 4648 section 5)",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice {
            choices: &[
                Choice {
                    value: "standard",
                    label: "Standard",
                },
                Choice {
                    value: "url_safe",
                    label: "URL-safe",
                },
            ],
            default: "standard",
        },
    },
    ArgSpec {
        key: "padding",
        label: "Padding",
        help: "End with = so the length is a multiple of four",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bool { default: true },
    },
];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "base64-encode",
    help: "Encode bytes as Base64",
    description:
        "RFC 4648 Base64 with the standard or the URL-safe alphabet, with or without = padding.",
    title: "Base64 encode",
    group: OpGroup::Encoding,
    names: &["To Base64"],
    keywords: &["b64", "atob", "btoa"],
    args: ARGS,
    build,
    summary: None,
};

/// The Transmuter transform these arguments map to.
pub(super) fn transform(args: &Args) -> Transform {
    let variant = match (args.alphabet, args.padding) {
        (Alphabet::Standard, true) => Base64Variant::Standard,
        (Alphabet::Standard, false) => Base64Variant::StandardNoPad,
        (Alphabet::UrlSafe, true) => Base64Variant::UrlSafe,
        (Alphabet::UrlSafe, false) => Base64Variant::UrlSafeNoPad,
    };
    Transform::Base64Encode { variant }
}

/// The adapter for these arguments.
pub(super) fn op(args: &Args) -> TransformOp {
    TransformOp::new(SPEC.id, transform(args), Split::Triplet)
}

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args: Args = parse_args(ARGS, args)?;
    Ok(Box::new(op(&args)))
}
