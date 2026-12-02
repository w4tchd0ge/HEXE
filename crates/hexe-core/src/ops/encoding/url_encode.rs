//! `url-encode`: adapter over [`Transform::UrlEncode`] for HEXE's three
//! modes, plus the two levels of CyberChef's "URL Encode" (`uri`, which
//! keeps the reserved characters, and `non_alphanumeric`, its "encode all
//! special chars"), which are written here.

use serde_json::Value;

use crate::transmuter::{Transform, UrlEncodeMode};

use crate::ops::adapter::{Split, TransformOp};
use crate::ops::{ArgKind, ArgSpec, ArgsError, Choice, OpCx, OpError, OpGroup, OpSpec, Operation};

use super::common::{impl_operation, typed, Out};

const ARGS: &[ArgSpec] = &[ArgSpec {
    key: "mode",
    label: "Encode",
    help: "Which bytes become %XX; the rest are written as they are",
    secret: false,
    required: false,
    random_len: None,
    kind: ArgKind::Choice {
        choices: &[
            Choice {
                value: "key_chars",
                label: "Key characters",
            },
            Choice {
                value: "non_unreserved",
                label: "All but unreserved",
            },
            Choice {
                value: "all_chars",
                label: "Every byte",
            },
            Choice {
                value: "uri",
                label: "All but reserved and alphanumeric",
            },
            Choice {
                value: "non_alphanumeric",
                label: "All but alphanumeric",
            },
        ],
        default: "key_chars",
    },
}];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "url-encode",
    help: "Percent-encode bytes",
    description:
        "Percent-encodes key characters only, everything but the unreserved set, or every byte. Two more modes are CyberChef's: all but letters, digits and the reserved characters :/?#[]@!$&'()*+,;=% (its default), and all but letters and digits (its \"encode all special chars\"). Works byte by byte, so non-UTF-8 input is encoded like any other.",
    title: "URL encode",
    group: OpGroup::Encoding,
    names: &["URL Encode"],
    keywords: &["percent"],
    args: ARGS,
    build,
    summary: None,
};

/// The adapter for one of the Transmuter's modes.
pub(super) fn op(mode: UrlEncodeMode) -> TransformOp {
    TransformOp::new(SPEC.id, Transform::UrlEncode { mode }, Split::Byte)
}

/// `url-encode` in one of CyberChef's two levels.
#[derive(Debug, Clone, Copy)]
struct Level {
    /// Keep the reserved characters (and `%`) as they are.
    keep_reserved: bool,
}

impl Level {
    fn go(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
        let digit = |nibble: u8| {
            DIGITS
                .get(usize::from(nibble & 0x0f))
                .copied()
                .unwrap_or(b'0')
        };
        let mut out = Out::new(cx, input.len());
        for &b in input {
            let safe = b.is_ascii_alphanumeric()
                || (self.keep_reserved && b":/?#[]@!$&'()*+,;=%".contains(&b));
            if safe {
                out.byte(b)?;
            } else {
                out.push(&[b'%', digit(b >> 4), digit(b)])?;
            }
        }
        Ok(out.finish())
    }
}

impl_operation!(Level, SPEC);

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(ARGS, args)?;
    Ok(match args.choice("mode") {
        "non_unreserved" => Box::new(op(UrlEncodeMode::NonUnreserved)),
        "all_chars" => Box::new(op(UrlEncodeMode::AllChars)),
        "uri" => Box::new(Level {
            keep_reserved: true,
        }),
        "non_alphanumeric" => Box::new(Level {
            keep_reserved: false,
        }),
        _ => Box::new(op(UrlEncodeMode::KeyChars)),
    })
}
