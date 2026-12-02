//! What the extractor operations share: compiling a pattern under the
//! engine's caps, the cost of a scan, and the result list (total line, sort,
//! unique) that CyberChef's extractors all end in.
//!
//! Every scan is `regex::bytes` over the raw input (linear time, compiled
//! size capped at [`REGEX_SIZE_LIMIT`]). The list is built under the step's
//! output cap: a result is counted against the cap when it is kept, so an
//! operation never collects more than it may return.

use std::cmp::Ordering;
use std::collections::HashSet;

use regex::bytes::{Regex, RegexBuilder};

use crate::ops::{ArgKind, ArgSpec, ArgsError, Capped, Cost, OpCx, OpError};

/// Compiled-size cap of every extractor pattern (bytes of program).
pub(super) const REGEX_SIZE_LIMIT: usize = 1 << 20;

/// A scan asks the run whether to go on at least this often (bytes).
const CHECK_EVERY: usize = 64 * 1024;

/// Work multiplier of a sort: the comparisons of a merge sort over at most
/// 2^32 results, each bounded by the bytes it reads.
const SORT_PASSES: u64 = 32;

/// Bytes held per result while a list is sorted or made unique (a slice).
const HELD_PER_RESULT: u64 = 16;
/// Extra bytes held per result by the set that makes a list unique.
const SEEN_PER_RESULT: u64 = 48;

/// `Display total`, as every extractor has it.
pub(super) const DISPLAY_TOTAL: ArgSpec = ArgSpec {
    key: "display_total",
    label: "Display total",
    help: "Start the output with the number of results and an empty line",
    secret: false,
    required: false,
    random_len: None,
    kind: ArgKind::Bool { default: false },
};

/// `Sort`, for the extractors that order text.
pub(super) const SORT: ArgSpec = ArgSpec {
    key: "sort",
    label: "Sort",
    help: "Order by bytes, ASCII letters compared without case; equal ones keep input order",
    secret: false,
    required: false,
    random_len: None,
    kind: ArgKind::Bool { default: false },
};

/// `Unique`, as every list extractor has it.
pub(super) const UNIQUE: ArgSpec = ArgSpec {
    key: "unique",
    label: "Unique",
    help: "Keep the first of identical results (compared byte for byte)",
    secret: false,
    required: false,
    random_len: None,
    kind: ArgKind::Bool { default: false },
};

/// An [`ArgsError`] keyed to `key`.
pub(super) fn invalid(key: &str, reason: impl Into<String>) -> ArgsError {
    ArgsError::Invalid {
        key: key.to_owned(),
        reason: reason.into(),
    }
}

/// The switches of a pattern a person wrote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Flags {
    /// Letters match in either case.
    pub(super) case_insensitive: bool,
    /// `^` and `$` match at line breaks.
    pub(super) multiline: bool,
    /// `.` matches a line break too.
    pub(super) dot_all: bool,
    /// Classes, `.` and word boundaries follow Unicode; off, they are ASCII
    /// and `.` is one byte.
    pub(super) unicode: bool,
}

impl Flags {
    /// The switches of HEXE's own patterns: nothing on but Unicode classes.
    pub(super) const BUILT_IN: Flags = Flags {
        case_insensitive: false,
        multiline: false,
        dot_all: false,
        unicode: true,
    };
}

/// Compiles `pattern` for the argument `key`. A syntax error names the byte
/// offset in the pattern (`regex: unclosed group at 3`); a pattern that is
/// too large once compiled is refused. The message never quotes the input.
pub(super) fn compile(pattern: &str, flags: Flags, key: &str) -> Result<Regex, ArgsError> {
    // Parsed on its own first, so the error can say where.
    let positioned = |kind: String, at: usize| invalid(key, format!("regex: {kind} at {at}"));
    let ast = regex_syntax::ast::parse::Parser::new()
        .parse(pattern)
        .map_err(|e| positioned(e.kind().to_string(), e.span().start.offset))?;
    regex_syntax::hir::translate::TranslatorBuilder::new()
        .utf8(false)
        .unicode(flags.unicode)
        .case_insensitive(flags.case_insensitive)
        .multi_line(flags.multiline)
        .dot_matches_new_line(flags.dot_all)
        .build()
        .translate(pattern, &ast)
        .map_err(|e| positioned(e.kind().to_string(), e.span().start.offset))?;
    RegexBuilder::new(pattern)
        .case_insensitive(flags.case_insensitive)
        .multi_line(flags.multiline)
        .dot_matches_new_line(flags.dot_all)
        .unicode(flags.unicode)
        .size_limit(REGEX_SIZE_LIMIT)
        .build()
        .map_err(|e| match e {
            regex::Error::CompiledTooBig(_) => {
                invalid(key, "regex: the pattern is too large once compiled")
            }
            // The syntax was checked above, so nothing else is expected.
            _ => invalid(key, "regex: the pattern does not compile"),
        })
}

/// What one scan of `passes` patterns over `input_len` bytes costs: linear
/// in the input, scaled by the size of the pattern (the program grows with
/// it), as the executor charges a flow step's scan.
pub(super) fn scan_work(pattern_len: usize, passes: u64, input_len: usize) -> u64 {
    let scale = u64::try_from(pattern_len / 256)
        .unwrap_or(u64::MAX)
        .saturating_add(1);
    Cost::linear(input_len)
        .work
        .saturating_mul(scale)
        .saturating_mul(passes)
}

/// Asks the run whether to go on, once per [`CHECK_EVERY`] bytes of progress.
#[derive(Debug, Default)]
pub(super) struct Ticker {
    next: usize,
}

impl Ticker {
    /// Checks the run when the scan has reached `pos` and a check is due.
    pub(super) fn at(&mut self, pos: usize, cx: &OpCx<'_>) -> Result<(), OpError> {
        if pos >= self.next {
            cx.check()?;
            self.next = pos.saturating_add(CHECK_EVERY);
        }
        Ok(())
    }
}

/// Calls `found` with every match of `regex`, left to right, none
/// overlapping. `regex` must not match the empty string.
pub(super) fn each_match<'a>(
    regex: &Regex,
    input: &'a [u8],
    cx: &OpCx<'_>,
    mut found: impl FnMut(&'a [u8]) -> Result<(), OpError>,
) -> Result<(), OpError> {
    let mut ticker = Ticker::default();
    let mut pos = 0;
    while pos <= input.len() {
        ticker.at(pos, cx)?;
        let Some(m) = regex.find_at(input, pos) else {
            break;
        };
        found(m.as_bytes())?;
        // An empty match cannot happen with these patterns; step anyway so
        // the loop always ends.
        pos = m.end().max(pos.saturating_add(usize::from(m.is_empty())));
    }
    Ok(())
}

/// How a list is ordered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Order {
    /// By bytes, ASCII letters folded to lower case.
    Text,
    /// Dotted IPv4 addresses by number, everything else after them as
    /// [`Order::Text`].
    Ip,
}

/// [`Order::Text`]: bytes compared with ASCII letters in lower case.
pub(super) fn text_order(a: &[u8], b: &[u8]) -> Ordering {
    a.iter()
        .map(u8::to_ascii_lowercase)
        .cmp(b.iter().map(u8::to_ascii_lowercase))
}

/// The number a dotted quad sorts by: its four parts read as decimal
/// numbers (a leading zero does not make one octal), most significant first.
fn quad_number(ip: &[u8]) -> Option<u64> {
    let mut number: u64 = 0;
    let mut parts = 0;
    for part in ip.split(|&b| b == b'.') {
        if part.is_empty() || part.len() > 4 || !part.iter().all(u8::is_ascii_digit) {
            return None;
        }
        let value = part
            .iter()
            .fold(0u64, |n, d| n * 10 + u64::from(d.wrapping_sub(b'0')));
        number = number * 256 + value;
        parts += 1;
    }
    (parts == 4).then_some(number)
}

/// [`Order::Ip`].
pub(super) fn ip_order(a: &[u8], b: &[u8]) -> Ordering {
    match (quad_number(a), quad_number(b)) {
        (Some(x), Some(y)) => x.cmp(&y),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => text_order(a, b),
    }
}

/// The list an extractor returns: one result per line, optionally sorted,
/// made unique and headed by a total.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Listing {
    /// Head the output with `Total found: N` and an empty line.
    pub(super) display_total: bool,
    /// Sort the results (stable).
    pub(super) sort: Option<Order>,
    /// Keep the first of identical results.
    pub(super) unique: bool,
}

/// Where the results of a scan go.
enum Sink<'a> {
    /// Straight into the output, in input order.
    Direct { out: Capped, count: usize },
    /// Held as slices of the input until the scan is over.
    Held {
        kept: Vec<&'a [u8]>,
        seen: Option<HashSet<&'a [u8]>>,
        /// Bytes the kept results need in the output, a line break each.
        bytes: usize,
        limit: usize,
    },
}

impl<'a> Sink<'a> {
    fn push(&mut self, result: &'a [u8]) -> Result<(), OpError> {
        match self {
            Sink::Direct { out, count } => {
                if *count > 0 {
                    out.push_byte(b'\n')?;
                }
                out.push(result)?;
                *count += 1;
            }
            Sink::Held {
                kept,
                seen,
                bytes,
                limit,
            } => {
                if seen.as_mut().is_some_and(|s| !s.insert(result)) {
                    return Ok(());
                }
                *bytes = bytes.saturating_add(result.len()).saturating_add(1);
                // The last result has no line break after it.
                if bytes.saturating_sub(1) > *limit {
                    return Err(OpError::OutputTooLarge { limit: *limit });
                }
                kept.push(result);
            }
        }
        Ok(())
    }
}

impl Listing {
    /// Bytes held beyond the input and the output for an input of
    /// `input_len` bytes whose results are at least `min_result` bytes long.
    pub(super) fn memory(&self, input_len: usize, min_result: usize) -> u64 {
        if self.sort.is_none() && !self.unique {
            return 0;
        }
        let results = u64::try_from(input_len / min_result.max(1))
            .unwrap_or(u64::MAX)
            .saturating_add(1);
        let each = HELD_PER_RESULT + if self.unique { SEEN_PER_RESULT } else { 0 };
        results.saturating_mul(each)
    }

    /// The work of ordering the results of an input of `input_len` bytes.
    pub(super) fn work(&self, input_len: usize) -> u64 {
        if self.sort.is_some() {
            Cost::linear(input_len).work.saturating_mul(SORT_PASSES)
        } else {
            0
        }
    }

    /// Runs `scan`, which hands over each result in input order, and
    /// returns the finished list within the run's output cap.
    pub(super) fn collect<'a>(
        &self,
        input: &'a [u8],
        cx: &OpCx<'_>,
        scan: impl FnOnce(&mut dyn FnMut(&'a [u8]) -> Result<(), OpError>) -> Result<(), OpError>,
    ) -> Result<Vec<u8>, OpError> {
        let mut sink = if self.sort.is_none() && !self.unique {
            Sink::Direct {
                out: Capped::new(cx.limit, input.len().min(4096)),
                count: 0,
            }
        } else {
            Sink::Held {
                kept: Vec::new(),
                seen: self.unique.then(HashSet::new),
                bytes: 0,
                limit: cx.limit,
            }
        };
        scan(&mut |result| sink.push(result))?;
        let (body, count) = match sink {
            Sink::Direct { out, count } => (out.into_inner(), count),
            Sink::Held {
                mut kept, bytes, ..
            } => {
                cx.check()?;
                match self.sort {
                    Some(Order::Text) => kept.sort_by(|a, b| text_order(a, b)),
                    Some(Order::Ip) => kept.sort_by(|a, b| ip_order(a, b)),
                    None => {}
                }
                cx.check()?;
                let mut out = Capped::new(cx.limit, bytes.saturating_sub(1));
                for (i, result) in kept.iter().enumerate() {
                    if i > 0 {
                        out.push_byte(b'\n')?;
                    }
                    out.push(result)?;
                }
                (out.into_inner(), kept.len())
            }
        };
        if self.display_total {
            with_total("Total found: ", count, body, cx.limit)
        } else {
            Ok(body)
        }
    }
}

/// `body` headed by `{label}{count}` and an empty line, within `limit`.
pub(super) fn with_total(
    label: &str,
    count: usize,
    mut body: Vec<u8>,
    limit: usize,
) -> Result<Vec<u8>, OpError> {
    let head = format!("{label}{count}\n\n");
    if head.len() > limit.saturating_sub(body.len()) {
        return Err(OpError::OutputTooLarge { limit });
    }
    body.splice(0..0, head.into_bytes());
    Ok(body)
}

/// An extractor that is one pattern and a [`Listing`].
#[derive(Debug)]
pub(super) struct PatternList {
    id: &'static str,
    regex: Regex,
    listing: Listing,
    /// Length of the shortest text the pattern can match.
    min_result: usize,
}

impl PatternList {
    /// Compiles one of HEXE's own patterns for operation `id`.
    pub(super) fn new(
        id: &'static str,
        pattern: &str,
        listing: Listing,
        min_result: usize,
    ) -> Result<Self, ArgsError> {
        Ok(Self {
            id,
            regex: compile(pattern, Flags::BUILT_IN, "")?,
            listing,
            min_result,
        })
    }
}

impl crate::ops::Operation for PatternList {
    fn id(&self) -> &str {
        self.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        self.listing
            .collect(input, cx, |found| each_match(&self.regex, input, cx, found))
    }

    fn cost(&self, input_len: usize) -> Cost {
        Cost {
            work: scan_work(self.regex.as_str().len(), 1, input_len)
                .saturating_add(self.listing.work(input_len)),
            memory: self.listing.memory(input_len, self.min_result),
        }
    }
}

/// The three list switches read from validated arguments.
pub(super) fn listing(args: &crate::ops::Args, order: Order) -> Listing {
    Listing {
        display_total: args.flag("display_total"),
        sort: args.flag("sort").then_some(order),
        unique: args.flag("unique"),
    }
}
