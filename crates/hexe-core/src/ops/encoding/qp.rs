//! `quoted-printable-encode`, `quoted-printable-decode`: RFC 2045 §6.7
//! quoted-printable over the `quoted_printable` crate (soft line breaks at
//! 76 characters).

use ::quoted_printable::{InputMode, Options, ParseMode};
use serde_json::Value;

use crate::ops::{ArgKind, ArgSpec, ArgsError, Choice, OpCx, OpError, OpGroup, OpSpec, Operation};

use super::common::{check_out, flag, impl_operation, invalid, typed};

const ENCODE_ARGS: &[ArgSpec] = &[ArgSpec {
    key: "line_breaks",
    label: "Line breaks",
    help: "Text keeps CRLF pairs as line breaks; binary encodes them as =0D=0A",
    secret: false,
    required: false,
    random_len: None,
    kind: ArgKind::Choice {
        choices: &[
            Choice {
                value: "text",
                label: "Text",
            },
            Choice {
                value: "binary",
                label: "Binary",
            },
        ],
        default: "text",
    },
}];

const DECODE_ARGS: &[ArgSpec] = &[flag(
    "strict",
    "Strict",
    "Fail on a malformed escape or an over-long line instead of passing it through",
    false,
)];

/// Registry entry for encoding.
pub(super) const ENCODE: OpSpec = OpSpec {
    id: "quoted-printable-encode",
    help: "Encode bytes as quoted-printable",
    description: "RFC 2045 quoted-printable: printable ASCII stays, = and every other byte becomes =XX, a space or tab at the end of a line is encoded, and lines are wrapped with soft breaks (=CRLF) at 76 characters. In text mode a CRLF pair is kept as a line break (a lone CR or LF is encoded); in binary mode it is encoded too. Any bytes are accepted, UTF-8 or not.",
    title: "Quoted-printable encode",
    group: OpGroup::Encoding,
    names: &["To Quoted Printable"],
    keywords: &["qp", "mime", "email", "rfc2045"],
    args: ENCODE_ARGS,
    build: build_encode,
    summary: None,
};

/// Registry entry for decoding.
pub(super) const DECODE: OpSpec = OpSpec {
    id: "quoted-printable-decode",
    help: "Decode quoted-printable to bytes",
    description: "Decodes RFC 2045 quoted-printable: =XX becomes a byte and a soft line break (= at the end of a line) is removed. As the RFC asks, white space at the end of a line is dropped and every line break comes out as CRLF; bytes that are not printable ASCII (so any non-ASCII or non-UTF-8 byte) are skipped. A malformed escape passes through as it is; strict mode fails on it, on a lower-case escape, on a byte that should have been encoded, on a lone CR or LF and on a line over 76 characters.",
    title: "Quoted-printable decode",
    group: OpGroup::Encoding,
    names: &["From Quoted Printable"],
    keywords: &["qp", "mime", "email", "rfc2045"],
    args: DECODE_ARGS,
    build: build_decode,
    summary: None,
};

/// `quoted-printable-encode`, built.
#[derive(Debug, Clone, Copy)]
struct Encode {
    binary: bool,
}

impl Encode {
    fn go(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        // The output is never shorter than the input, so an input over the
        // cap is refused before the crate allocates anything.
        if input.len() > cx.limit {
            return Err(OpError::OutputTooLarge { limit: cx.limit });
        }
        cx.check()?;
        let mode = if self.binary {
            InputMode::Binary
        } else {
            InputMode::Text
        };
        let out =
            ::quoted_printable::encode_with_options(input, Options::default().input_mode(mode));
        check_out(out.into_bytes(), cx)
    }
}

impl_operation!(Encode, ENCODE);

/// `quoted-printable-decode`, built.
#[derive(Debug, Clone, Copy)]
struct Decode {
    strict: bool,
}

impl Decode {
    fn go(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        cx.check()?;
        let mode = if self.strict {
            ParseMode::Strict
        } else {
            ParseMode::Robust
        };
        let out = ::quoted_printable::decode(input, mode)
            .map_err(|e| invalid(0, format!("invalid quoted-printable ({e})")))?;
        check_out(out, cx)
    }
}

impl_operation!(Decode, DECODE);

fn build_encode(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(ENCODE_ARGS, args)?;
    Ok(Box::new(Encode {
        binary: args.choice("line_breaks") == "binary",
    }))
}

fn build_decode(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(DECODE_ARGS, args)?;
    Ok(Box::new(Decode {
        strict: args.flag("strict"),
    }))
}
