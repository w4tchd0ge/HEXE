//! `strings`: runs of printable characters in the input (CyberChef's
//! "Strings", after the Unix tool).
//!
//! CyberChef builds one pattern, `unit{min,}`, where a unit is a character
//! of the chosen class alone (single byte), with a NUL after it (16-bit
//! little-endian), before it (big-endian), or optionally on either side
//! (all); the null-terminated classes add one NUL at the end. A counted
//! repetition of a Unicode class compiles to a program that grows with the
//! minimum, so HEXE scans for `unit+` and keeps the results with at least
//! `min_length` characters. The two find the same strings: a unit chain is
//! fixed by the text, so the search starts and ends in the same places and a
//! result that is too short hides no longer one (a test compares the two
//! patterns on arbitrary input).
//!
//! The classes are CyberChef's. The Unicode ones are matched over UTF-8 and
//! cover every plane; CyberChef's stop at U+FFFF and, on input that is not
//! UTF-8, treat each byte as a Latin-1 character, which HEXE does not: bytes
//! that are not UTF-8 are in no Unicode class.

use regex::bytes::Regex;
use serde_json::Value;

use super::common::{
    compile, each_match, listing, scan_work, Flags, Listing, Order, DISPLAY_TOTAL, SORT, UNIQUE,
};
use crate::ops::{
    ArgKind, ArgSpec, Args, ArgsError, Choice, Cost, OpCx, OpError, OpGroup, OpSpec, Operation,
};

/// Largest minimum length accepted.
const MAX_MIN_LENGTH: i64 = 1 << 20;

const ENCODINGS: &[Choice] = &[
    Choice {
        value: "single_byte",
        label: "Single byte",
    },
    Choice {
        value: "le16",
        label: "16-bit littleendian",
    },
    Choice {
        value: "be16",
        label: "16-bit bigendian",
    },
    Choice {
        value: "all",
        label: "All",
    },
];

const MATCH_TYPES: &[Choice] = &[
    Choice {
        value: "ascii_alnum",
        label: "Alphanumeric + punctuation (A)",
    },
    Choice {
        value: "ascii_printable",
        label: "All printable chars (A)",
    },
    Choice {
        value: "ascii_null_terminated",
        label: "Null-terminated strings (A)",
    },
    Choice {
        value: "unicode_alnum",
        label: "Alphanumeric + punctuation (U)",
    },
    Choice {
        value: "unicode_printable",
        label: "All printable chars (U)",
    },
    Choice {
        value: "unicode_null_terminated",
        label: "Null-terminated strings (U)",
    },
];

const ARGS: &[ArgSpec] = &[
    ArgSpec {
        key: "encoding",
        label: "Encoding",
        help: "16-bit: a NUL byte beside each character; All: with or without",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice {
            choices: ENCODINGS,
            default: "single_byte",
        },
    },
    ArgSpec {
        key: "min_length",
        label: "Minimum length",
        help: "Shortest string kept, in characters",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Int {
            min: 1,
            max: MAX_MIN_LENGTH,
            default: 4,
        },
    },
    ArgSpec {
        key: "match_type",
        label: "Match",
        help: "(A) classes are ASCII; (U) classes are Unicode, read as UTF-8",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice {
            choices: MATCH_TYPES,
            default: "ascii_alnum",
        },
    },
    DISPLAY_TOTAL,
    SORT,
    UNIQUE,
];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "strings",
    title: "Strings",
    group: OpGroup::Extract,
    help: "Runs of printable characters, one per line",
    description: "Lists the runs of at least Minimum length printable characters in the input, like the Unix strings tool. The 16-bit encodings look for a NUL byte after (little-endian) or before (big-endian) each character, which finds UTF-16 text in the Basic Latin range; All accepts both and plain bytes, and the NUL bytes stay in the result. Null-terminated classes keep only runs followed by a NUL, which is part of the result. The input is read as bytes: with an ASCII class every other byte ends a string; with a Unicode class bytes that are not UTF-8 end one.",
    names: &["Strings"],
    keywords: &["printable", "binary", "text", "utf16", "null terminated"],
    args: ARGS,
    build,
    summary: None,
};

/// The pattern for one configuration: `(?:unit)+`, then a NUL for the
/// null-terminated classes.
fn pattern(encoding: &str, match_type: &str) -> String {
    let class = match match_type {
        "ascii_printable" | "ascii_null_terminated" => r"[\x20-\x7e]",
        "unicode_alnum" => r"[\pL\pN\pP\pZ]",
        "unicode_printable" | "unicode_null_terminated" => r"[\pL\pM\pZ\pS\pN\pP]",
        // `ascii_alnum`: letters, digits and CyberChef's punctuation list.
        _ => r#"[A-Za-z0-9/\-:.,_$%'"()<>= !\[\]{}@]"#,
    };
    let unit = match encoding {
        "le16" => format!(r"{class}\x00"),
        "be16" => format!(r"\x00{class}"),
        "all" => format!(r"\x00?{class}\x00?"),
        _ => class.to_owned(),
    };
    let end = if match_type.ends_with("null_terminated") {
        r"\x00"
    } else {
        ""
    };
    format!("(?:{unit})+{end}")
}

/// A built `strings` step.
#[derive(Debug)]
struct Strings {
    regex: Regex,
    /// Fewest characters a result has.
    min_length: usize,
    listing: Listing,
}

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = Args::parse(ARGS, args)?;
    let match_type = args.choice("match_type");
    let flags = Flags {
        unicode: match_type.starts_with("unicode"),
        ..Flags::BUILT_IN
    };
    Ok(Box::new(Strings {
        regex: compile(&pattern(args.choice("encoding"), match_type), flags, "")?,
        min_length: usize::try_from(args.int("min_length")).unwrap_or(1).max(1),
        listing: listing(&args, Order::Text),
    }))
}

/// The characters of a result: every byte that starts a UTF-8 character and
/// is not a NUL (no class contains NUL, so each is one unit of the pattern).
fn characters(result: &[u8]) -> usize {
    result
        .iter()
        .filter(|&&b| b != 0 && b & 0xC0 != 0x80)
        .count()
}

impl Operation for Strings {
    fn id(&self) -> &str {
        SPEC.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        self.listing.collect(input, cx, |found| {
            each_match(&self.regex, input, cx, |result| {
                if characters(result) >= self.min_length {
                    found(result)?;
                }
                Ok(())
            })
        })
    }

    fn cost(&self, input_len: usize) -> Cost {
        Cost {
            work: scan_work(self.regex.as_str().len(), 1, input_len)
                .saturating_add(self.listing.work(input_len)),
            memory: self.listing.memory(input_len, self.min_length),
        }
    }
}
