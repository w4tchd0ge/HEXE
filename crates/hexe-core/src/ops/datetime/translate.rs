//! `translate-datetime`: a date read in one fixed layout and offset and
//! written in another (CyberChef's Translate DateTime Format, with fixed
//! layouts instead of Moment.js format strings and fixed offsets instead
//! of named time zones).

use serde_json::Value;
use time::UtcOffset;

use super::common::{
    at_offset, choice, input_text, offset_arg, parse_offset, typed, Layout, Layouts, INPUT_LAYOUTS,
    OUTPUT_LAYOUTS,
};
use crate::ops::{check_len, ArgSpec, ArgsError, OpCx, OpError, OpGroup, OpSpec, Operation};

const ARGS: &[ArgSpec] = &[
    choice(
        "input_format",
        "Input format",
        "How the date is written",
        INPUT_LAYOUTS,
        "standard",
    ),
    offset_arg(
        "input_offset",
        "Input offset",
        "For a date without one: UTC or a fixed ±hh:mm",
    ),
    choice(
        "output_format",
        "Output format",
        "How to write it",
        OUTPUT_LAYOUTS,
        "verbose",
    ),
    offset_arg(
        "output_offset",
        "Output offset",
        "Write it at this fixed offset: UTC or ±hh:mm",
    ),
];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "translate-datetime",
    title: "Translate date and time format",
    group: OpGroup::DateTime,
    help: "Rewrite a date in another layout or offset",
    description: "Reads a date (surrounding whitespace ignored) in one layout and writes it \
                  in another, moved to the output offset. The layouts are a fixed list: \
                  CyberChef's built-in ones (`DD/MM/YYYY HH:mm:ss`, `MM/DD/YYYY HH:mm:ss`, \
                  `YYYY-MM-DD HH:mm:ss`, the verbose `dddd Do MMMM YYYY HH:mm:ss Z z`, UNIX \
                  seconds and milliseconds, Automatic) plus RFC 3339, RFC 2822, ISO 8601 \
                  and `ddd D MMMM YYYY HH:mm:ss`; there are no free-form format strings. \
                  Offsets are UTC or fixed `±hh:mm`; named time zones (and their \
                  abbreviations, which the verbose layout writes only as `UTC`) are not \
                  supported. A date that does not fit is an error, not CyberChef's `Invalid \
                  format.` text. Years outside -9999 to 9999 are refused. The input must be \
                  UTF-8 text (else an error at the first invalid byte).",
    names: &["Translate DateTime Format"],
    keywords: &[
        "date", "time", "format", "convert", "timezone", "offset", "parse",
    ],
    args: ARGS,
    build,
    summary: None,
};

/// `translate-datetime`, built.
#[derive(Debug, Clone)]
struct Translate {
    input: Layout,
    input_offset: UtcOffset,
    output: Layout,
    output_offset: UtcOffset,
    layouts: Layouts,
}

impl Translate {
    fn go(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        let text = input_text(input)?;
        let dt = self.layouts.read(self.input, text, self.input_offset)?;
        let dt = at_offset(dt, self.output_offset)?;
        check_len(self.layouts.write(self.output, dt)?.into_bytes(), limit)
    }
}

impl Operation for Translate {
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
    Ok(Box::new(Translate {
        input: Layout::from_value("input_format", args.choice("input_format"))?,
        input_offset: parse_offset("input_offset", args.text("input_offset"))?,
        output: Layout::from_value("output_format", args.choice("output_format"))?,
        output_offset: parse_offset("output_offset", args.text("output_offset"))?,
        layouts: Layouts::compile("output_format")?,
    }))
}
