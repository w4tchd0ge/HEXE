//! `ip-format`: rewrites IPv4 addresses, one per line, between dotted
//! decimal, one decimal number, one octal number and eight hex digits.

use serde_json::Value;

use crate::ops::{ArgKind, ArgSpec, ArgsError, Choice, OpCx, OpError, OpGroup, OpSpec, Operation};

use super::common::{impl_operation, invalid, pieces, trimmed, typed, Out};

const FORMATS: &[Choice] = &[
    Choice {
        value: "dotted_decimal",
        label: "Dotted decimal",
    },
    Choice {
        value: "decimal",
        label: "Decimal",
    },
    Choice {
        value: "octal",
        label: "Octal",
    },
    Choice {
        value: "hex",
        label: "Hex",
    },
];

const ARGS: &[ArgSpec] = &[
    ArgSpec {
        key: "input_format",
        label: "Input format",
        help: "How the addresses are written",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice {
            choices: FORMATS,
            default: "dotted_decimal",
        },
    },
    ArgSpec {
        key: "output_format",
        label: "Output format",
        help: "How to write them",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice {
            choices: FORMATS,
            default: "dotted_decimal",
        },
    },
];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "ip-format",
    help: "Change the notation of IPv4 addresses",
    description: "Reads one IPv4 address per line in the input format and writes it in the output format: dotted decimal (192.168.1.1), decimal (3232235777), octal (030052000401) or hex (c0a80101). Empty lines are dropped. When both formats are the same the lines pass through unchecked; otherwise a line that is not an address in the input format (which includes any non-UTF-8 line) fails with its offset.",
    title: "Change IP format",
    group: OpGroup::Encoding,
    names: &["Change IP format"],
    keywords: &["ipv4", "address", "dotted", "inet_aton", "ssrf"],
    args: ARGS,
    build,
    summary: None,
};

/// A notation of an IPv4 address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    DottedDecimal,
    Decimal,
    Octal,
    Hex,
}

impl Format {
    fn from_choice(value: &str) -> Format {
        match value {
            "decimal" => Self::Decimal,
            "octal" => Self::Octal,
            "hex" => Self::Hex,
            _ => Self::DottedDecimal,
        }
    }

    /// Reads `text` (no surrounding whitespace) as an address.
    fn parse(self, text: &str) -> Option<u32> {
        let digits_only = |t: &str, radix: u32| {
            (!t.is_empty() && t.chars().all(|c| c.is_digit(radix)))
                .then(|| u32::from_str_radix(t, radix).ok())
                .flatten()
        };
        match self {
            Self::DottedDecimal => {
                let mut octets = [0u8; 4];
                let mut parts = text.split('.');
                for slot in &mut octets {
                    let part = parts.next()?;
                    *slot = u8::try_from(digits_only(part, 10)?).ok()?;
                }
                parts.next().is_none().then(|| u32::from_be_bytes(octets))
            }
            Self::Decimal => digits_only(text, 10),
            Self::Octal => digits_only(text, 8),
            Self::Hex => {
                let text = text
                    .strip_prefix("0x")
                    .or_else(|| text.strip_prefix("0X"))
                    .unwrap_or(text);
                let digits: String = text
                    .chars()
                    .filter(|c| !matches!(c, ' ' | ':' | '.' | '-'))
                    .collect();
                (digits.len() == 8)
                    .then(|| digits_only(&digits, 16))
                    .flatten()
            }
        }
    }

    /// Writes `address` in this notation.
    fn write(self, address: u32) -> String {
        match self {
            Self::DottedDecimal => {
                let [a, b, c, d] = address.to_be_bytes();
                format!("{a}.{b}.{c}.{d}")
            }
            Self::Decimal => address.to_string(),
            Self::Octal => format!("0{address:o}"),
            Self::Hex => format!("{address:08x}"),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::DottedDecimal => "dotted decimal",
            Self::Decimal => "decimal",
            Self::Octal => "octal",
            Self::Hex => "hex",
        }
    }
}

/// `ip-format`, built.
#[derive(Debug, Clone, Copy)]
struct IpFormat {
    from: Format,
    to: Format,
}

impl IpFormat {
    fn go(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let mut out = Out::new(cx, input.len());
        let mut first = true;
        for (offset, line) in pieces(input, b"\n") {
            let (lead, text) = trimmed(line);
            let same = self.from == self.to;
            // A blank line (a CR left by a CRLF ending) is dropped too when
            // converting.
            if line.is_empty() || (text.is_empty() && !same) {
                out.work(line.len().max(1))?;
                continue;
            }
            if !first {
                out.byte(b'\n')?;
            }
            first = false;
            if same {
                out.push(line)?;
                continue;
            }
            let bad = || {
                invalid(
                    offset + lead,
                    format!("not an IPv4 address in {}", self.from.name()),
                )
            };
            let address = std::str::from_utf8(text)
                .ok()
                .and_then(|t| self.from.parse(t))
                .ok_or_else(bad)?;
            out.push(self.to.write(address).as_bytes())?;
        }
        Ok(out.finish())
    }
}

impl_operation!(IpFormat, SPEC);

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(ARGS, args)?;
    Ok(Box::new(IpFormat {
        from: Format::from_choice(args.choice("input_format")),
        to: Format::from_choice(args.choice("output_format")),
    }))
}
