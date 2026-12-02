//! `sort`: sort the items (lines by default) of the input.
//!
//! The sort is stable in every order: items that compare equal keep their
//! input order (and, with Reverse, the reverse of it, because Reverse turns
//! the sorted list around). The orders:
//!
//! - **Alphabetical (case sensitive)**: by bytes, which for UTF-8 text is by
//!   code point.
//! - **Alphabetical (case insensitive)**: by the lower-cased characters
//!   (Unicode mapping), by code point; a byte that is not valid UTF-8 sorts
//!   after every character.
//! - **IP address**: IPv4 dotted quads (four decimal numbers 0-255, ASCII
//!   whitespace around the item ignored) by value; everything else after
//!   them, by bytes.
//! - **Numeric** / **Numeric (hexadecimal)**: natural order. An item is read
//!   as alternating runs of digits and other bytes; runs are compared in
//!   turn, numbers by value (any length, leading zeros ignored), other runs
//!   by bytes, a number before a non-number, a shorter item before a longer
//!   one that starts the same. Items that are equal that way (`7` and `07`)
//!   are ordered by bytes. No signs, no decimal points.
//! - **Length**: by number of characters (a byte that is not valid UTF-8
//!   counts as one).

use std::cmp::Ordering;

use serde_json::Value;

use super::lines::{
    char_count, delimiter_arg, flag, slice, wide, Splitter, Ticker, DELIMITER_HELP, MAX_ITEMS,
};
use crate::ops::{
    ArgKind, ArgSpec, Args, ArgsError, Capped, Choice, Cost, OpCx, OpError, OpGroup, OpSpec,
    Operation,
};

/// Bytes held per item: its slice in the list and in the merge buffer.
const BYTES_PER_ITEM: u64 = 32;
/// Items sorted in one go before the cancellable merges start.
const RUN: usize = 1024;

const ARGS: &[ArgSpec] = &[
    delimiter_arg("delimiter", "Delimiter", DELIMITER_HELP, "\\n"),
    flag("reverse", "Reverse", "Turn the sorted list around.", false),
    ArgSpec {
        key: "order",
        label: "Order",
        help: "Equal items keep their input order.",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice {
            choices: &[
                Choice {
                    value: "alphabetical_case_sensitive",
                    label: "Alphabetical (case sensitive)",
                },
                Choice {
                    value: "alphabetical_case_insensitive",
                    label: "Alphabetical (case insensitive)",
                },
                Choice {
                    value: "ip_address",
                    label: "IP address",
                },
                Choice {
                    value: "numeric",
                    label: "Numeric",
                },
                Choice {
                    value: "numeric_hexadecimal",
                    label: "Numeric (hexadecimal)",
                },
                Choice {
                    value: "length",
                    label: "Length",
                },
            ],
            default: "alphabetical_case_sensitive",
        },
    },
];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "sort",
    title: "Sort",
    group: OpGroup::Text,
    help: "Sort lines or delimited items",
    description: "Splits the input on the delimiter, sorts the items and joins them again. Orders: alphabetical by bytes (code points for UTF-8), alphabetical ignoring case (Unicode lower case), IPv4 address, numeric and hexadecimal natural order (digit runs by value: Photo-2 before Photo-10), length in characters. The sort is stable: equal items keep their input order, and Reverse turns the whole sorted list around. Items are never decoded or changed, so input that is not valid UTF-8 is sorted as the bytes it is. At most 4,000,000 items.",
    names: &[],
    keywords: &["order", "lines", "natural", "ip", "numeric", "alphabetical"],
    args: ARGS,
    build,
    summary: None,
};

/// How two items are compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Order {
    Bytes,
    CaseInsensitive,
    Ip,
    Numeric,
    Hexadecimal,
    Length,
}

/// A built `sort`.
#[derive(Debug, Clone)]
pub(super) struct Sort {
    splitter: Splitter,
    reverse: bool,
    order: Order,
    /// Most items taken ([`MAX_ITEMS`]; tests lower it).
    pub(super) max_items: usize,
}

fn build(raw: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    build_sort(raw).map(|op| Box::new(op) as Box<dyn Operation>)
}

/// Builds the operation itself (tests lower its item cap).
pub(super) fn build_sort(raw: &Value) -> Result<Sort, ArgsError> {
    let args = Args::parse(ARGS, raw)?;
    Ok(Sort {
        splitter: Splitter::new(args.bytes("delimiter")),
        reverse: args.flag("reverse"),
        order: match args.choice("order") {
            "alphabetical_case_insensitive" => Order::CaseInsensitive,
            "ip_address" => Order::Ip,
            "numeric" => Order::Numeric,
            "numeric_hexadecimal" => Order::Hexadecimal,
            "length" => Order::Length,
            _ => Order::Bytes,
        },
        max_items: MAX_ITEMS,
    })
}

/// The characters of `bytes` lower-cased, as numbers: a code point, or
/// `0x110000 + b` for a byte that is not valid UTF-8.
fn folded(bytes: &[u8]) -> impl Iterator<Item = u32> + '_ {
    bytes.utf8_chunks().flat_map(|chunk| {
        chunk
            .valid()
            .chars()
            .flat_map(char::to_lowercase)
            .map(u32::from)
            .chain(chunk.invalid().iter().map(|b| 0x11_0000 + u32::from(*b)))
    })
}

/// The value of an IPv4 dotted quad, ASCII whitespace around it ignored.
fn ipv4(item: &[u8]) -> Option<u32> {
    let mut parts = item.trim_ascii().split(|b| *b == b'.');
    let mut value = 0u32;
    for _ in 0..4 {
        let part = parts.next()?;
        if part.is_empty() || part.len() > 8 || !part.iter().all(u8::is_ascii_digit) {
            return None;
        }
        let octet = part.iter().fold(0u32, |n, d| n * 10 + u32::from(d - b'0'));
        if octet > 255 {
            return None;
        }
        value = value << 8 | octet;
    }
    parts.next().is_none().then_some(value)
}

/// Splits `bytes` into its leading run (digits or not) and the rest.
fn split_run(bytes: &[u8], is_digit: fn(&u8) -> bool) -> Option<(bool, &[u8], &[u8])> {
    let digits = is_digit(bytes.first()?);
    let len = bytes.iter().take_while(|b| is_digit(b) == digits).count();
    let (run, rest) = bytes.split_at_checked(len)?;
    Some((digits, run, rest))
}

/// Two digit runs by value: leading zeros dropped, then the longer is the
/// larger, then digit by digit (case-insensitively, for hexadecimal).
fn compare_numbers(a: &[u8], b: &[u8]) -> Ordering {
    fn strip(n: &[u8]) -> &[u8] {
        let zeros = n.iter().take_while(|d| **d == b'0').count();
        n.get(zeros..).unwrap_or_default()
    }
    let (a, b) = (strip(a), strip(b));
    a.len().cmp(&b.len()).then_with(|| {
        a.iter()
            .map(u8::to_ascii_lowercase)
            .cmp(b.iter().map(u8::to_ascii_lowercase))
    })
}

/// Natural order (see the module docs), by bytes when the runs are equal.
fn natural(a: &[u8], b: &[u8], is_digit: fn(&u8) -> bool) -> Ordering {
    let (mut rest_a, mut rest_b) = (a, b);
    loop {
        match (split_run(rest_a, is_digit), split_run(rest_b, is_digit)) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some((da, run_a, next_a)), Some((db, run_b, next_b))) => {
                let by_run = match (da, db) {
                    (true, true) => compare_numbers(run_a, run_b),
                    (true, false) => Ordering::Less,
                    (false, true) => Ordering::Greater,
                    (false, false) => run_a.cmp(run_b),
                };
                if by_run != Ordering::Equal {
                    return by_run;
                }
                rest_a = next_a;
                rest_b = next_b;
            }
        }
    }
}

impl Order {
    /// A total order on items (a stable sort keeps the input order of items
    /// it calls equal).
    fn compare(self, a: &[u8], b: &[u8]) -> Ordering {
        match self {
            Order::Bytes => a.cmp(b),
            Order::CaseInsensitive => folded(a).cmp(folded(b)),
            Order::Ip => match (ipv4(a), ipv4(b)) {
                (Some(x), Some(y)) => x.cmp(&y),
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => a.cmp(b),
            },
            Order::Numeric => natural(a, b, u8::is_ascii_digit),
            Order::Hexadecimal => natural(a, b, u8::is_ascii_hexdigit),
            Order::Length => char_count(a).cmp(&char_count(b)),
        }
    }
}

/// Appends the stable merge of the sorted runs `left` and `right` to `out`.
fn merge<'a>(
    left: &[&'a [u8]],
    right: &[&'a [u8]],
    out: &mut Vec<&'a [u8]>,
    order: Order,
    ticker: &mut Ticker<'_, '_>,
) -> Result<(), OpError> {
    let (mut i, mut j) = (0, 0);
    loop {
        let item = match (left.get(i), right.get(j)) {
            // The left item goes first unless the right one is strictly
            // smaller: that is what keeps the sort stable.
            (Some(l), Some(r)) if order.compare(r, l) == Ordering::Less => {
                j += 1;
                *r
            }
            (Some(l), _) => {
                i += 1;
                *l
            }
            (None, Some(r)) => {
                j += 1;
                *r
            }
            (None, None) => return Ok(()),
        };
        ticker.tick(item.len() + 16)?;
        out.push(item);
    }
}

/// A stable merge sort that checks for cancellation as it goes.
fn sort_items(items: &mut Vec<&[u8]>, order: Order, cx: &OpCx<'_>) -> Result<(), OpError> {
    for run in items.chunks_mut(RUN) {
        cx.check()?;
        run.sort_by(|a, b| order.compare(a, b));
    }
    let mut ticker = Ticker::new(cx);
    let mut buffer: Vec<&[u8]> = Vec::with_capacity(items.len());
    let mut width = RUN;
    while width < items.len() {
        buffer.clear();
        for pair in items.chunks(width.saturating_mul(2)) {
            let (left, right) = pair.split_at(width.min(pair.len()));
            merge(left, right, &mut buffer, order, &mut ticker)?;
        }
        std::mem::swap(items, &mut buffer);
        width = width.saturating_mul(2);
    }
    Ok(())
}

impl Operation for Sort {
    fn id(&self) -> &str {
        SPEC.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        // The output is a permutation of the input's items: the same size.
        if input.len() > cx.limit {
            return Err(OpError::OutputTooLarge { limit: cx.limit });
        }
        let mut ticker = Ticker::new(cx);
        let mut items: Vec<&[u8]> = Vec::new();
        for range in self.splitter.items(input) {
            if items.len() >= self.max_items {
                return Err(OpError::Refused(format!(
                    "more than {} items to sort",
                    self.max_items
                )));
            }
            ticker.tick(range.len() + 1)?;
            items.push(slice(input, &range));
        }
        sort_items(&mut items, self.order, cx)?;
        if self.reverse {
            items.reverse();
        }
        let mut out = Capped::new(cx.limit, input.len());
        for (i, item) in items.iter().enumerate() {
            if i > 0 {
                out.push(self.splitter.delimiter())?;
            }
            out.push(item)?;
            ticker.tick(item.len() + 1)?;
        }
        Ok(out.into_inner())
    }

    fn cost(&self, input_len: usize) -> Cost {
        // n log n comparisons over the input's bytes, and two lists of
        // item slices held while sorting.
        let passes = u64::from(usize::BITS - input_len.leading_zeros()).max(1);
        let items = self.splitter.max_items(input_len).min(self.max_items);
        Cost {
            work: Cost::linear(input_len).work.saturating_mul(passes),
            memory: wide(items).saturating_mul(BYTES_PER_ITEM),
        }
    }
}
