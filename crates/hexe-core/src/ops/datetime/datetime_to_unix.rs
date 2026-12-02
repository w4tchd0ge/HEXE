//! `datetime-to-unix`: a date read in one of the fixed layouts, written as
//! a UNIX timestamp (CyberChef's To UNIX Timestamp).

use serde_json::Value;
use time::UtcOffset;

use super::common::{
    at_offset, choice, flag, floor_div, input_text, offset_arg, parse_offset, typed, units_arg,
    Layout, Layouts, Unit, INPUT_LAYOUTS,
};
use crate::ops::{check_len, ArgSpec, ArgsError, OpCx, OpError, OpGroup, OpSpec, Operation};

const ARGS: &[ArgSpec] = &[
    units_arg("units", "Units"),
    choice(
        "format",
        "Input format",
        "How the date is written",
        INPUT_LAYOUTS,
        "auto",
    ),
    offset_arg(
        "offset",
        "Offset",
        "For a date without one: UTC or a fixed ±hh:mm",
    ),
    flag(
        "show_datetime",
        "Show parsed datetime",
        "Follow the number with the date read, in UTC",
        true,
    ),
];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "datetime-to-unix",
    title: "To UNIX timestamp",
    group: OpGroup::DateTime,
    help: "Read a date and write its UNIX timestamp",
    description: "Reads a date (surrounding whitespace ignored) in the chosen layout, or the \
                  first of RFC 3339, ISO 8601 (a date alone is midnight), `YYYY-MM-DD \
                  HH:mm:ss`, RFC 2822, `ddd D MMMM YYYY HH:mm:ss` and the verbose layout \
                  that fits, and writes the seconds, milliseconds, microseconds or \
                  nanoseconds since 1970-01-01 00:00:00 UTC, rounded down. A date without an \
                  offset is at the given fixed offset (UTC by default, as CyberChef's Treat \
                  as UTC). With Show parsed datetime the number is followed by the date in \
                  CyberChef's layout, `(Sun 1 April 2001 00:00:00 UTC)`. Named time zones \
                  are not read; years outside -9999 to 9999 are refused. The input must be \
                  UTF-8 text (else an error at the first invalid byte).",
    names: &["To UNIX Timestamp"],
    keywords: &[
        "epoch",
        "unix time",
        "posix",
        "date",
        "time",
        "timestamp",
        "parse",
    ],
    args: ARGS,
    build,
    summary: None,
};

/// `datetime-to-unix`, built.
#[derive(Debug, Clone)]
struct DateTimeToUnix {
    unit: Unit,
    layout: Layout,
    offset: UtcOffset,
    show: bool,
    layouts: Layouts,
}

impl DateTimeToUnix {
    fn go(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        let text = input_text(input)?;
        let dt = self.layouts.read(self.layout, text, self.offset)?;
        let value = floor_div(dt.unix_timestamp_nanos(), self.unit.ns());
        let mut out = value.to_string();
        if self.show {
            let utc = at_offset(dt, UtcOffset::UTC)?;
            out = format!("{out} ({})", self.layouts.write(Layout::CyberChef, utc)?);
        }
        check_len(out.into_bytes(), limit)
    }
}

impl Operation for DateTimeToUnix {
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
    Ok(Box::new(DateTimeToUnix {
        unit: Unit::from_value("units", args.choice("units"))?,
        layout: Layout::from_value("format", args.choice("format"))?,
        offset: parse_offset("offset", args.text("offset"))?,
        show: args.flag("show_datetime"),
        layouts: Layouts::compile("format")?,
    }))
}
