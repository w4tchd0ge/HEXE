//! `unix-to-datetime`: a UNIX timestamp (s / ms / µs / ns since
//! 1970-01-01T00:00:00Z) written as a date (CyberChef's From UNIX
//! Timestamp).

use serde_json::Value;

use super::common::{
    choice, decimal_prefix, from_unix_nanos, input_text, offset_arg, parse_offset, refused, typed,
    units_arg, Layout, Layouts, Unit, OUTPUT_LAYOUTS, OUT_OF_RANGE,
};
use crate::ops::{check_len, ArgSpec, ArgsError, OpCx, OpError, OpGroup, OpSpec, Operation};
use time::UtcOffset;

const ARGS: &[ArgSpec] = &[
    units_arg("units", "Units"),
    choice(
        "format",
        "Output format",
        "How the date is written",
        OUTPUT_LAYOUTS,
        "cyberchef",
    ),
    offset_arg(
        "offset",
        "Offset",
        "Write the date at this fixed offset: UTC or ±hh:mm",
    ),
];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "unix-to-datetime",
    title: "From UNIX timestamp",
    group: OpGroup::DateTime,
    help: "Write a UNIX timestamp as a date",
    description: "Reads a UNIX timestamp (a count of seconds, milliseconds, microseconds or \
                  nanoseconds since 1970-01-01 00:00:00 UTC, negative before it) and writes \
                  the date it names. The default layout is CyberChef's: `Mon 1 January 2001 \
                  11:00:00 UTC`, with milliseconds for the units below a second. The number \
                  is read exactly, as JavaScript's parseFloat would find it: leading spaces, \
                  a sign, digits, a fraction and an exponent; anything after it is ignored. \
                  CyberChef's layout shows the time cut to the millisecond toward zero as \
                  JavaScript's Date does; the other layouts keep nanoseconds. Dates are in \
                  UTC or a fixed offset; years outside -9999 to 9999 are refused. The input \
                  must be UTF-8 text (else an error at the first invalid byte).",
    names: &["From UNIX Timestamp"],
    keywords: &["epoch", "unix time", "posix", "date", "time", "timestamp"],
    args: ARGS,
    build,
    summary: None,
};

/// `unix-to-datetime`, built.
#[derive(Debug, Clone)]
struct UnixToDateTime {
    unit: Unit,
    layout: Layout,
    offset: UtcOffset,
    layouts: Layouts,
}

impl UnixToDateTime {
    fn go(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        let text = input_text(input)?;
        let (value, _) = decimal_prefix(text)
            .map_err(|_| refused(OUT_OF_RANGE))?
            .ok_or_else(|| refused("no number at the start of the input"))?;
        let ns = value
            .scaled(self.unit.ns_exponent())
            .map_err(|_| refused(OUT_OF_RANGE))?
            .trunc();
        let out = if self.layout == Layout::CyberChef {
            // CyberChef builds a JavaScript Date, which keeps whole
            // milliseconds (cut toward zero).
            let ms = ns / Unit::Ms.ns() * Unit::Ms.ns();
            let dt = super::common::at_offset(from_unix_nanos(ms)?, self.offset)?;
            if self.unit == Unit::S {
                self.layouts.write(Layout::CyberChef, dt)?
            } else {
                self.layouts.write_cyberchef_ms(dt)?
            }
        } else {
            let dt = super::common::at_offset(from_unix_nanos(ns)?, self.offset)?;
            self.layouts.write(self.layout, dt)?
        };
        check_len(out.into_bytes(), limit)
    }
}

impl Operation for UnixToDateTime {
    fn id(&self) -> &str {
        SPEC.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.go(input, limit)
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        self.go(input, cx.limit)
    }
}

fn build(raw: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(ARGS, raw)?;
    Ok(Box::new(UnixToDateTime {
        unit: Unit::from_value("units", args.choice("units"))?,
        layout: Layout::from_value("format", args.choice("format"))?,
        offset: parse_offset("offset", args.text("offset"))?,
        layouts: Layouts::compile("format")?,
    }))
}
