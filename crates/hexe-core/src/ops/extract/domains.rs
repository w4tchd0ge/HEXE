//! `extract-domains`: domain names in the input (CyberChef's "Extract
//! domains").
//!
//! CyberChef's pattern is, between two word boundaries, one or more labels
//! each followed by a dot and then a top-level name of 2 to 63 letters. A
//! label is letters and digits in runs joined by single hyphens, optionally
//! after `xn--`, and a look-ahead limits it to 63 characters. There is no
//! list of real top-level names (and none is added here): `report.pdf` is
//! a domain to this pattern.
//!
//! The 63-character look-ahead cannot be written for a linear-time engine
//! without a pattern of impractical size, so the work is split:
//!
//! 1. the same pattern without the look-ahead finds candidates. Every
//!    match of CyberChef's pattern lies inside one, and a candidate whose
//!    labels all fit is exactly CyberChef's match;
//! 2. a candidate with a label that is too long is walked by hand
//!    ([`walk`]), following what a backtracking engine does with the
//!    look-ahead: from each start, as many fitting labels as possible, then
//!    a top-level name; else the search moves on.
//!
//! Tests compare the two steps with the hand walk alone and, where no label
//! is too long, with the plain pattern.

use regex::bytes::Regex;
use serde_json::Value;

use super::common::{
    compile, each_match, listing, scan_work, Flags, Listing, Order, Ticker, DISPLAY_TOTAL, SORT,
    UNIQUE,
};
use crate::ops::{
    ArgKind, ArgSpec, Args, ArgsError, Cost, OpCx, OpError, OpGroup, OpSpec, Operation,
};

/// Longest label and longest top-level name (RFC 1035 section 2.3.4).
const MAX_LABEL: usize = 63;

/// Work of the hand walk per 64 bytes, beside the scan: in a candidate
/// with a label that is too long, each of the at most 32 starts in a run of
/// 63 bytes reads that run again.
const WALK_PASSES: u64 = 32;

const ARGS: &[ArgSpec] = &[
    DISPLAY_TOTAL,
    SORT,
    UNIQUE,
    ArgSpec {
        key: "underscore",
        label: "Underscore (DMARC, DKIM, etc)",
        help: "Allow _ in a label, as in _dmarc.example.com",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bool { default: false },
    },
];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "extract-domains",
    title: "Extract domains",
    group: OpGroup::Extract,
    help: "Domain names, one per line",
    description: "Lists the fully qualified domain names in the input: labels of ASCII letters, digits and single hyphens (at most 63 characters each, optionally starting with xn--), joined by dots and ending in a top-level name of 2 to 63 letters. No list of real top-level names is used, so file.txt is listed too. Paths are not included: use Extract URLs for whole URLs. The input is read as bytes; any byte outside the label characters ends a name.",
    names: &["Extract domains"],
    keywords: &["domain", "hostname", "host", "fqdn", "dns", "ioc"],
    args: ARGS,
    build,
    summary: None,
};

/// The shortest name: `a.bc`.
const MIN_RESULT: usize = 4;

/// CyberChef's pattern without the look-ahead for the label length.
/// `underscore` adds `_` to the label characters.
pub(super) fn candidate_pattern(underscore: bool) -> String {
    let a = if underscore {
        "[A-Za-z0-9_]"
    } else {
        "[A-Za-z0-9]"
    };
    format!(r"\b(?:(?:[Xx][Nn]--)?{a}+(?:-{a}+)*\.)+[A-Za-z]{{2,63}}\b")
}

/// A built `extract-domains` step.
#[derive(Debug)]
struct ExtractDomains {
    regex: Regex,
    underscore: bool,
    listing: Listing,
}

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = Args::parse(ARGS, args)?;
    let underscore = args.flag("underscore");
    // ASCII word boundaries and classes, as in JavaScript.
    let flags = Flags {
        unicode: false,
        ..Flags::BUILT_IN
    };
    Ok(Box::new(ExtractDomains {
        regex: compile(&candidate_pattern(underscore), flags, "")?,
        underscore,
        listing: listing(&args, Order::Text),
    }))
}

/// A word character of JavaScript's `\b`.
fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// A character a label is made of, beside the hyphen.
fn is_label_char(b: u8, underscore: bool) -> bool {
    b.is_ascii_alphanumeric() || (underscore && b == b'_')
}

/// Why no label starts at a position.
enum NoLabel {
    /// The run of label characters there is longer than [`MAX_LABEL`]; it
    /// ends at this offset.
    TooLong(usize),
    /// The run is not a label, or no dot follows it.
    Other,
}

/// The label that starts at `at`: the offset of the dot after it.
///
/// A label is the whole run of label characters and hyphens up to that dot
/// (a dot cannot be inside one), so it either fits the pattern as a whole
/// or not at all.
fn label(text: &[u8], at: usize, underscore: bool) -> Result<usize, NoLabel> {
    let in_run = |b: &u8| is_label_char(*b, underscore) || *b == b'-';
    let run_len = |from: usize| {
        text.get(from..)
            .unwrap_or_default()
            .iter()
            .take_while(|b| in_run(b))
            .count()
    };
    let len = text
        .get(at..)
        .unwrap_or_default()
        .iter()
        .take(MAX_LABEL + 1)
        .take_while(|b| in_run(b))
        .count();
    if len > MAX_LABEL {
        return Err(NoLabel::TooLong(at + run_len(at)));
    }
    let end = at + len;
    if text.get(end) != Some(&b'.') {
        return Err(NoLabel::Other);
    }
    let run = text.get(at..end).unwrap_or_default();
    // With `xn--` in front the rest must be a label; without it the double
    // hyphen could not match.
    let rest = match run.get(..4) {
        Some(prefix) if prefix.eq_ignore_ascii_case(b"xn--") => run.get(4..).unwrap_or_default(),
        _ => run,
    };
    let fits = !rest.is_empty()
        && rest.first() != Some(&b'-')
        && rest.last() != Some(&b'-')
        && !rest.windows(2).any(|pair| pair == b"--");
    if fits {
        Ok(end)
    } else {
        Err(NoLabel::Other)
    }
}

/// The top-level name that starts at `at`: the offset after it. It is the
/// whole run of letters there, 2 to 63 of them, with no word character
/// after it (`[a-z]{2,63}\b`: a shorter piece of the run would end between
/// two letters, where there is no word boundary).
fn top_level(text: &[u8], at: usize) -> Option<usize> {
    let len = text
        .get(at..)
        .unwrap_or_default()
        .iter()
        .take(MAX_LABEL + 1)
        .take_while(|b| b.is_ascii_alphabetic())
        .count();
    let end = at + len;
    let bounded = text.get(end).is_none_or(|b| !is_word(*b));
    ((2..=MAX_LABEL).contains(&len) && bounded).then_some(end)
}

/// The match of CyberChef's pattern that starts at `start` (`Ok`: where it
/// ends), or where the search can go on (`Err`).
///
/// A backtracking engine takes labels while it can, then wants a top-level
/// name; failing that it gives labels back one at a time, and a label it
/// gave back can itself be read as the top-level name when it starts with 2
/// to 63 letters and a non-word character.
fn match_at(text: &[u8], start: usize, underscore: bool) -> Result<usize, usize> {
    let mut pos = start;
    let mut labels = 0usize;
    // Where the match ends when a later label is given back.
    let mut fallback = None;
    let stop = loop {
        match label(text, pos, underscore) {
            Ok(dot) => {
                if labels > 0 {
                    fallback = top_level(text, pos).or(fallback);
                }
                labels += 1;
                pos = dot + 1;
            }
            Err(no_label) => break no_label,
        }
    };
    if labels > 0 {
        if let Some(end) = top_level(text, pos).or(fallback) {
            return Ok(end);
        }
    }
    // No match from `start`. Then none starts before `pos` either: a later
    // start has the same labels after it and fewer before. Where the run at
    // `pos` is too long for a label, every start in it that leaves more
    // than 63 characters fails as well.
    let resume = match stop {
        NoLabel::TooLong(run_end) => pos.max(run_end.saturating_sub(MAX_LABEL)),
        NoLabel::Other => pos,
    };
    Err(resume.max(start + 1))
}

/// Hands every match of CyberChef's pattern in `text` to `found`, as
/// (start, end), left to right. `text` must start where a word starts or at
/// the start of the input.
pub(super) fn walk(
    text: &[u8],
    underscore: bool,
    cx: &OpCx<'_>,
    found: &mut dyn FnMut(usize, usize) -> Result<(), OpError>,
) -> Result<(), OpError> {
    let mut ticker = Ticker::default();
    let mut start = 0;
    while let Some(&b) = text.get(start) {
        ticker.at(start, cx)?;
        let boundary = start
            .checked_sub(1)
            .and_then(|i| text.get(i))
            .is_none_or(|before| !is_word(*before));
        if !(boundary && is_label_char(b, underscore)) {
            start += 1;
            continue;
        }
        match match_at(text, start, underscore) {
            Ok(end) => {
                found(start, end)?;
                start = end.max(start + 1);
            }
            Err(resume) => start = resume,
        }
    }
    Ok(())
}

impl Operation for ExtractDomains {
    fn id(&self) -> &str {
        SPEC.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        self.listing.collect(input, cx, |found| {
            each_match(&self.regex, input, cx, |candidate| {
                if candidate
                    .split(|&b| b == b'.')
                    .all(|label| label.len() <= MAX_LABEL)
                {
                    return found(candidate);
                }
                walk(candidate, self.underscore, cx, &mut |start, end| {
                    found(candidate.get(start..end).unwrap_or_default())
                })
            })
        })
    }

    fn cost(&self, input_len: usize) -> Cost {
        Cost {
            work: scan_work(self.regex.as_str().len(), 1, input_len)
                .saturating_add(Cost::linear(input_len).work.saturating_mul(WALK_PASSES))
                .saturating_add(self.listing.work(input_len)),
            memory: self.listing.memory(input_len, MIN_RESULT),
        }
    }
}
