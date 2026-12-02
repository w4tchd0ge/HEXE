//! `hex-decode`: by default the adapter over [`Transform::HexDecode`]
//! (whitespace, `:`/`,`/`-` separators and `0x`/`\x` prefixes tolerated,
//! anything else an error). The `auto` mode is CyberChef's "From Hex" with
//! the Auto delimiter: every non-hex byte separates, nothing fails.

use serde_json::Value;

use crate::transmuter::Transform;

use crate::ops::adapter::{Split, TransformOp};
use crate::ops::{ArgKind, ArgSpec, ArgsError, Choice, OpCx, OpError, OpGroup, OpSpec, Operation};

use super::common::{impl_operation, typed, Out};

const ARGS: &[ArgSpec] = &[ArgSpec {
    key: "mode",
    label: "Separators",
    help: "Known separators only (anything else is an error), or any non-hex byte",
    secret: false,
    required: false,
    random_len: None,
    kind: ArgKind::Choice {
        choices: &[
            Choice {
                value: "separators",
                label: "Known separators",
            },
            Choice {
                value: "auto",
                label: "Auto (any non-hex byte)",
            },
        ],
        default: "separators",
    },
}];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "hex-decode",
    help: "Decode hex digits to bytes",
    description: "Decodes pairs of hex digits in either case. By default whitespace, the separators : , - and the prefixes 0x and \\x are skipped and any other byte (so any non-UTF-8 byte), or an odd number of digits, fails. In auto mode every byte that is not a hex digit, and every 0x, separates runs of digits; a run is read two digits at a time and an odd last digit is a byte of its own; nothing fails.",
    title: "Hex decode",
    group: OpGroup::Encoding,
    names: &["From Hex"],
    keywords: &["base16"],
    args: ARGS,
    build,
    summary: None,
};

/// The adapter (the default mode).
pub(super) fn op() -> TransformOp {
    TransformOp::new(SPEC.id, Transform::HexDecode, Split::No)
}

/// `hex-decode` in auto mode.
#[derive(Debug, Clone, Copy)]
struct Auto;

impl Auto {
    fn go(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let mut out = Out::new(cx, input.len() / 2);
        // The first digit of a pair, while its run goes on.
        let mut high: Option<u8> = None;
        let mut i = 0;
        while let Some(&b) = input.get(i) {
            let is_0x = b == b'0' && matches!(input.get(i + 1), Some(b'x' | b'X'));
            // A radix-16 digit is below 16.
            let nibble = char::from(b)
                .to_digit(16)
                .and_then(|d| u8::try_from(d).ok())
                .filter(|_| !is_0x);
            match (nibble, high.take()) {
                (Some(low), Some(h)) => out.byte(h << 4 | low)?,
                (Some(n), None) => {
                    high = Some(n);
                    out.work(1)?;
                }
                // The run ends: an odd last digit is a byte of its own.
                (None, Some(h)) => out.byte(h)?,
                (None, None) => out.work(1)?,
            }
            i += if is_0x { 2 } else { 1 };
        }
        if let Some(h) = high {
            out.byte(h)?;
        }
        Ok(out.finish())
    }
}

impl_operation!(Auto, SPEC);

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(ARGS, args)?;
    Ok(match args.choice("mode") {
        "auto" => Box::new(Auto),
        _ => Box::new(op()),
    })
}
