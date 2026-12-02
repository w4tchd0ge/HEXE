//! `hex-encode`: two lower-case hex digits per byte. With its default
//! arguments it is the adapter over [`Transform::HexEncode`] (no
//! separators); a delimiter, a prefix or a line length make it CyberChef's
//! "To Hex".

use serde_json::Value;

use crate::transmuter::Transform;

use crate::ops::adapter::{Split, TransformOp};
use crate::ops::{ArgSpec, ArgsError, OpCx, OpError, OpGroup, OpSpec, Operation};

use super::common::{delimiter, impl_operation, int, typed, usize_arg, Out};

const ARGS: &[ArgSpec] = &[
    delimiter(
        "delimiter",
        "Delimiter",
        "Written between two bytes (a space gives CyberChef's default)",
        "",
    ),
    delimiter(
        "prefix",
        "Prefix",
        "Written before every byte (0x, \\\\x, %)",
        "",
    ),
    int(
        "bytes_per_line",
        "Bytes per line",
        "Start a new line after this many bytes; 0 for one line",
        (0, 65536, 0),
    ),
];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "hex-encode",
    help: "Encode bytes as hex digits",
    description: "Two lower-case hex digits per byte, by default with no separator. A delimiter is written between bytes, a prefix before each byte, and a line break after a number of bytes (the delimiter stays before the break). Any bytes are accepted, UTF-8 or not.",
    title: "Hex encode",
    group: OpGroup::Encoding,
    names: &["To Hex"],
    keywords: &["base16"],
    args: ARGS,
    build,
    summary: None,
};

/// The adapter (the default arguments).
pub(super) fn op() -> TransformOp {
    TransformOp::new(SPEC.id, Transform::HexEncode, Split::Byte)
}

/// `hex-encode` with a delimiter, a prefix or a line length.
#[derive(Debug, Clone)]
struct Delimited {
    delimiter: Vec<u8>,
    prefix: Vec<u8>,
    bytes_per_line: usize,
}

impl Delimited {
    fn go(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        const DIGITS: &[u8; 16] = b"0123456789abcdef";
        let digit = |nibble: u8| {
            DIGITS
                .get(usize::from(nibble & 0x0f))
                .copied()
                .unwrap_or(b'0')
        };
        let per_byte = 2 + self.delimiter.len() + self.prefix.len();
        let mut out = Out::new(cx, input.len().saturating_mul(per_byte));
        for (i, &b) in input.iter().enumerate() {
            let last = i + 1 == input.len();
            out.push(&self.prefix)?;
            out.push(&[digit(b >> 4), digit(b)])?;
            if !last {
                out.push(&self.delimiter)?;
                if self.bytes_per_line > 0 && (i + 1) % self.bytes_per_line == 0 {
                    out.byte(b'\n')?;
                }
            }
        }
        Ok(out.finish())
    }
}

impl_operation!(Delimited, SPEC);

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(ARGS, args)?;
    let delimited = Delimited {
        delimiter: args.bytes("delimiter").to_vec(),
        prefix: args.bytes("prefix").to_vec(),
        bytes_per_line: usize_arg(&args, "bytes_per_line"),
    };
    if delimited.delimiter.is_empty()
        && delimited.prefix.is_empty()
        && delimited.bytes_per_line == 0
    {
        return Ok(Box::new(op()));
    }
    Ok(Box::new(delimited))
}
