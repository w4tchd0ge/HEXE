//! `filetime-to-unix` and `unix-to-filetime`: Windows FILETIME (100 ns
//! ticks since 1601-01-01T00:00:00Z) ↔ a UNIX timestamp (CyberChef's
//! Windows Filetime to UNIX Timestamp and UNIX Timestamp to Windows
//! Filetime). Exact decimal arithmetic, as CyberChef's BigNumber.

use serde_json::Value;

use super::common::{choice, decimal, input_text, refused, typed, units_arg, Dec, TooLarge, Unit};
use crate::ops::{
    check_len, ArgSpec, ArgsError, Choice, OpCx, OpError, OpGroup, OpSpec, Operation,
};

/// FILETIME ticks from 1601-01-01 to the UNIX epoch (Microsoft, "Converting
/// a time_t value to a FILETIME": 116444736000000000).
const EPOCH_TICKS: i128 = 116_444_736_000_000_000;

/// How a FILETIME is written.
const FILETIME_FORMATS: &[Choice<'static>] = &[
    Choice {
        value: "decimal",
        label: "Decimal",
    },
    Choice {
        value: "hex_be",
        label: "Hex (big endian)",
    },
    Choice {
        value: "hex_le",
        label: "Hex (little endian)",
    },
];

/// A FILETIME's written form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    Decimal,
    HexBe,
    HexLe,
}

impl Form {
    fn from_value(key: &str, value: &str) -> Result<Form, ArgsError> {
        match value {
            "decimal" => Ok(Form::Decimal),
            "hex_be" => Ok(Form::HexBe),
            "hex_le" => Ok(Form::HexLe),
            _ => Err(super::common::bad_arg(key, "not a FILETIME format")),
        }
    }
}

/// Ticks of 100 ns in one unit, as a power of ten.
const fn ticks_exponent(unit: Unit) -> i32 {
    unit.ns_exponent() - 2
}

// ---- filetime-to-unix -------------------------------------------------------

const TO_UNIX_ARGS: &[ArgSpec] = &[
    units_arg("units", "Output units"),
    choice(
        "input_format",
        "Input format",
        "How the FILETIME is written",
        FILETIME_FORMATS,
        "decimal",
    ),
];

/// Registry entry for FILETIME → UNIX.
pub(super) const TO_UNIX: OpSpec = OpSpec {
    id: "filetime-to-unix",
    title: "Windows FILETIME to UNIX timestamp",
    group: OpGroup::DateTime,
    help: "Windows FILETIME to a UNIX timestamp",
    description: "Reads a Windows FILETIME (a count of 100-nanosecond ticks since \
                  1601-01-01 00:00:00 UTC) written in decimal, big-endian hex or \
                  little-endian hex (byte pairs reversed, as CyberChef reads them) and writes \
                  the UNIX timestamp in seconds, milliseconds, microseconds or nanoseconds, \
                  exactly, with a fraction where the ticks do not divide (CyberChef's output). \
                  Surrounding whitespace is ignored; empty input gives empty output. Hex is \
                  whole and unsigned, without a 0x prefix. The input must be UTF-8 text \
                  (else an error at the first invalid byte).",
    names: &["Windows Filetime to UNIX Timestamp"],
    keywords: &[
        "filetime",
        "windows",
        "ntfs",
        "ldap",
        "epoch",
        "1601",
        "timestamp",
    ],
    args: TO_UNIX_ARGS,
    build: build_to_unix,
    summary: None,
};

/// `filetime-to-unix`, built.
#[derive(Debug, Clone)]
struct FiletimeToUnix {
    unit: Unit,
    form: Form,
}

impl FiletimeToUnix {
    fn go(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        if input.is_empty() {
            return Ok(Vec::new());
        }
        let text = input_text(input)?;
        let ticks = match self.form {
            Form::Decimal => decimal(text)?,
            Form::HexBe => Dec::int(hex_value(text.as_bytes())?),
            Form::HexLe => Dec::int(hex_value(&swap_read(text.as_bytes())?)?),
        };
        let unix = ticks
            .checked_add(Dec::int(-EPOCH_TICKS))?
            .scaled(-ticks_exponent(self.unit))?;
        check_len(unix.to_string().into_bytes(), limit)
    }
}

impl Operation for FiletimeToUnix {
    fn id(&self) -> &str {
        TO_UNIX.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.go(input, limit)
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        self.go(input, cx.limit)
    }
}

fn build_to_unix(raw: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(TO_UNIX_ARGS, raw)?;
    Ok(Box::new(FiletimeToUnix {
        unit: Unit::from_value("units", args.choice("units"))?,
        form: Form::from_value("input_format", args.choice("input_format"))?,
    }))
}

/// The value of a whole, unsigned hex number (either case).
fn hex_value(hex: &[u8]) -> Result<i128, OpError> {
    if hex.is_empty() || !hex.iter().all(u8::is_ascii_hexdigit) {
        return Err(refused("not a hex number"));
    }
    let significant = std::str::from_utf8(hex)
        .map_err(|_| refused("not a hex number"))?
        .trim_start_matches('0');
    if significant.is_empty() {
        return Ok(0);
    }
    u128::from_str_radix(significant, 16)
        .ok()
        .and_then(|v| i128::try_from(v).ok())
        .ok_or_else(|| OpError::from(TooLarge))
}

/// Little-endian hex read as CyberChef does: byte pairs taken from the
/// end; with an odd number of digits the last digit comes first.
fn swap_read(hex: &[u8]) -> Result<Vec<u8>, OpError> {
    if !hex.iter().all(u8::is_ascii_hexdigit) {
        return Err(refused("not a hex number"));
    }
    let mut out = Vec::with_capacity(hex.len());
    let even = hex.len() - hex.len() % 2;
    if hex.len() % 2 == 1 {
        out.extend(hex.last());
    }
    for pair in hex.get(..even).unwrap_or_default().chunks(2).rev() {
        out.extend_from_slice(pair);
    }
    Ok(out)
}

// ---- unix-to-filetime -------------------------------------------------------

const FROM_UNIX_ARGS: &[ArgSpec] = &[
    units_arg("units", "Input units"),
    choice(
        "output_format",
        "Output format",
        "How to write the FILETIME",
        FILETIME_FORMATS,
        "decimal",
    ),
];

/// Registry entry for UNIX → FILETIME.
pub(super) const FROM_UNIX: OpSpec = OpSpec {
    id: "unix-to-filetime",
    title: "UNIX timestamp to Windows FILETIME",
    group: OpGroup::DateTime,
    help: "UNIX timestamp to a Windows FILETIME",
    description: "Reads a UNIX timestamp in seconds, milliseconds, microseconds or \
                  nanoseconds (a decimal number, exactly: a sign, a fraction and an exponent \
                  are accepted) and writes the Windows FILETIME, the count of 100-nanosecond \
                  ticks since 1601-01-01 00:00:00 UTC, in decimal (with a fraction where the \
                  nanoseconds do not divide, as CyberChef writes it), big-endian hex or \
                  little-endian hex (byte pairs reversed, CyberChef's rule for an odd digit). \
                  Hex needs a whole, non-negative tick count. Surrounding whitespace is \
                  ignored; empty input gives empty output. The input must be UTF-8 text \
                  (else an error at the first invalid byte).",
    names: &["UNIX Timestamp to Windows Filetime"],
    keywords: &[
        "filetime",
        "windows",
        "ntfs",
        "ldap",
        "epoch",
        "1601",
        "timestamp",
    ],
    args: FROM_UNIX_ARGS,
    build: build_from_unix,
    summary: None,
};

/// `unix-to-filetime`, built.
#[derive(Debug, Clone)]
struct UnixToFiletime {
    unit: Unit,
    form: Form,
}

impl UnixToFiletime {
    fn go(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        if input.is_empty() {
            return Ok(Vec::new());
        }
        let text = input_text(input)?;
        let ticks = decimal(text)?
            .scaled(ticks_exponent(self.unit))?
            .checked_add(Dec::int(EPOCH_TICKS))?;
        let out = match self.form {
            Form::Decimal => ticks.to_string(),
            Form::HexBe | Form::HexLe => {
                let whole = ticks
                    .as_int()
                    .and_then(|t| u128::try_from(t).ok())
                    .ok_or_else(|| {
                        refused("hex needs a whole, non-negative number of 100 ns ticks")
                    })?;
                let hex = format!("{whole:x}");
                if self.form == Form::HexLe {
                    swap_write(&hex)
                } else {
                    hex
                }
            }
        };
        check_len(out.into_bytes(), limit)
    }
}

impl Operation for UnixToFiletime {
    fn id(&self) -> &str {
        FROM_UNIX.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.go(input, limit)
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        self.go(input, cx.limit)
    }
}

fn build_from_unix(raw: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(FROM_UNIX_ARGS, raw)?;
    Ok(Box::new(UnixToFiletime {
        unit: Unit::from_value("units", args.choice("units"))?,
        form: Form::from_value("output_format", args.choice("output_format"))?,
    }))
}

/// Little-endian hex written as CyberChef does: the digit pairs from the
/// end; with an odd number of digits the first one is written last as
/// `0d`. `hex` is ASCII.
fn swap_write(hex: &str) -> String {
    let bytes = hex.as_bytes();
    let mut out = String::with_capacity(bytes.len() + 1);
    let odd = bytes.len() % 2;
    let (head, pairs) = bytes.split_at(odd);
    for pair in pairs.chunks(2).rev() {
        out.push_str(std::str::from_utf8(pair).unwrap_or_default());
    }
    if let Some(&first) = head.first() {
        out.push('0');
        out.push(char::from(first));
    }
    out
}
