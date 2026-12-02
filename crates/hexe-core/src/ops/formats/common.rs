//! Helpers shared by the format operations: argument specs, typed argument
//! reading, and input errors.

use serde_json::Value;

use crate::ops::{ArgKind, ArgSpec, Args, ArgsError, ByteFormat, OpError};

/// The formats an indent argument may be written in (escaped text by
/// default, as CyberChef's `\t`).
pub(super) const INDENT_FORMATS: &[ByteFormat] =
    &[ByteFormat::Escaped, ByteFormat::Utf8, ByteFormat::Hex];

/// An indent argument: bytes, written as escaped text.
pub(super) const fn indent(
    key: &'static str,
    help: &'static str,
    max: usize,
    default: &'static str,
) -> ArgSpec<'static> {
    ArgSpec {
        key,
        label: "Indent",
        help,
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bytes {
            max,
            formats: INDENT_FORMATS,
            default_format: ByteFormat::Escaped,
            default,
        },
    }
}

/// A checkbox argument.
pub(super) const fn flag(
    key: &'static str,
    label: &'static str,
    help: &'static str,
    default: bool,
) -> ArgSpec<'static> {
    ArgSpec {
        key,
        label,
        help,
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bool { default },
    }
}

/// Validates the wire arguments against `specs` and returns them typed.
pub(super) fn typed(specs: &[ArgSpec<'_>], raw: &Value) -> Result<Args, ArgsError> {
    let args = Args::parse(specs, raw)?;
    if let Some(key) = args.missing() {
        return Err(ArgsError::Missing {
            key: key.to_owned(),
        });
    }
    Ok(args)
}

/// An [`OpError::Invalid`] at `offset`.
pub(super) fn invalid(offset: usize, message: impl Into<String>) -> OpError {
    OpError::Invalid {
        offset,
        message: message.into(),
    }
}

/// `usize` from a `u64` byte position (saturating on 32-bit targets).
pub(super) fn to_usize(n: u64) -> usize {
    usize::try_from(n).unwrap_or(usize::MAX)
}
