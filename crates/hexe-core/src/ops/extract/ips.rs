//! `extract-ips`: IPv4 and IPv6 addresses in the input (CyberChef's
//! "Extract IP addresses").
//!
//! **IPv4** is CyberChef's pattern: four parts, all decimal (0 to 255) or
//! all octal (`0` and up to three octal digits), with no digit before the
//! address and none after it. CyberChef says the last two with look-behind
//! and look-ahead; here the pattern takes the byte after the address into
//! the match (a capture group holds the address), and the byte before is
//! checked by hand: a candidate with a digit before it is dropped and the
//! search goes on one byte later, which is where CyberChef's would go on.
//! `1.2.3.4.5.6.7.8` gives `1.2.3.4` and `5.6.7.8`, as there.
//!
//! **IPv6 is HEXE's own pattern** ([`super::patterns::ipv6`]): an address in
//! the text forms of RFC 4291 that is not a piece of a longer run of groups:
//! no hex digit, and no hex digit and colon, right before it; no hex digit,
//! and no colon and hex digit, right after it. So nine groups give nothing,
//! where a piece of them would be a wrong address. CyberChef's pattern
//! depends on the rest of the line and on back-references (of two
//! compressed addresses on one line it finds only the last, and of nine
//! groups it returns eight with a colon). Like CyberChef, no dotted tail is
//! read: `::ffff:192.0.2.1` gives `::ffff:192`.

use regex::bytes::Regex;
use serde_json::Value;

use super::common::{
    compile, listing, scan_work, Flags, Listing, Order, Ticker, DISPLAY_TOTAL, UNIQUE,
};
use super::patterns;
use crate::ops::{
    ArgKind, ArgSpec, Args, ArgsError, Cost, OpCx, OpError, OpGroup, OpSpec, Operation,
};

const ARGS: &[ArgSpec] = &[
    ArgSpec {
        key: "ipv4",
        label: "IPv4",
        help: "Dotted addresses, decimal or octal parts",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bool { default: true },
    },
    ArgSpec {
        key: "ipv6",
        label: "IPv6",
        help: "Eight groups, or fewer with one ::",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bool { default: false },
    },
    ArgSpec {
        key: "remove_local",
        label: "Remove local IPv4 addresses",
        help: "Drop 10., 127., 192.168. and 172.16. to 172.31.",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bool { default: false },
    },
    DISPLAY_TOTAL,
    ArgSpec {
        key: "sort",
        label: "Sort",
        help: "IPv4 by number, then the rest by bytes; equal ones keep input order",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bool { default: false },
    },
    UNIQUE,
];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "extract-ips",
    title: "Extract IP addresses",
    group: OpGroup::Extract,
    help: "IPv4 and IPv6 addresses, one per line",
    description: "Lists the IPv4 and IPv6 addresses in the input. IPv4: four parts, all decimal (0 to 255) or all octal, with no digit right before or after; 1.2.3.4.5.6.7.8 gives 1.2.3.4 and 5.6.7.8, so check the input. IPv6: eight groups of hex digits, or fewer with one ::, that are not a piece of a longer run of groups; each address is read on its own, where CyberChef's result depends on the rest of the line. With neither kind chosen the output is empty. The input is read as bytes and need not be UTF-8.",
    names: &["Extract IP addresses"],
    keywords: &["ip", "ipv4", "ipv6", "address", "network", "ioc"],
    args: ARGS,
    build,
    summary: None,
};

/// Which kind of address a capture group holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    V4,
    V6,
}

/// A built `extract-ips` step.
#[derive(Debug)]
struct ExtractIps {
    /// `None` when neither kind is chosen.
    regex: Option<Regex>,
    /// The kind each capture group holds, group 1 first.
    kinds: Vec<Kind>,
    remove_local: bool,
    listing: Listing,
}

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = Args::parse(ARGS, args)?;
    let mut alternatives = Vec::new();
    let mut kinds = Vec::new();
    // IPv4 first, as CyberChef tries it first.
    if args.flag("ipv4") {
        alternatives.push(format!("({})(?:[^0-9]|$)", patterns::ipv4()));
        kinds.push(Kind::V4);
    }
    if args.flag("ipv6") {
        // After it: the end, or neither a hex digit nor a colon and one.
        alternatives.push(format!(
            "({})(?:[^0-9A-Fa-f:]|:(?:[^0-9A-Fa-f]|$)|$)",
            patterns::ipv6(false)
        ));
        kinds.push(Kind::V6);
    }
    let regex = if alternatives.is_empty() {
        None
    } else {
        // Bytes, not characters: the byte after an address may be anything.
        let flags = Flags {
            unicode: false,
            ..Flags::BUILT_IN
        };
        Some(compile(&alternatives.join("|"), flags, "")?)
    };
    Ok(Box::new(ExtractIps {
        regex,
        kinds,
        remove_local: args.flag("remove_local"),
        listing: listing(&args, Order::Ip),
    }))
}

/// CyberChef's local addresses, by how the text starts: `10.`, `127.`,
/// `192.168.` and `172.16.` to `172.31.`.
fn is_local(ip: &[u8]) -> bool {
    ip.starts_with(b"10.")
        || ip.starts_with(b"127.")
        || ip.starts_with(b"192.168.")
        || (ip.starts_with(b"172.")
            && matches!(
                ip.get(4..7),
                Some(
                    [b'1', b'6'..=b'9', b'.']
                        | [b'2', b'0'..=b'9', b'.']
                        | [b'3', b'0' | b'1', b'.']
                )
            ))
}

impl ExtractIps {
    /// Hands every address to `found`, left to right.
    fn scan<'a>(
        &self,
        regex: &Regex,
        input: &'a [u8],
        cx: &OpCx<'_>,
        found: &mut dyn FnMut(&'a [u8]) -> Result<(), OpError>,
    ) -> Result<(), OpError> {
        let mut locations = regex.capture_locations();
        let mut ticker = Ticker::default();
        let mut pos = 0;
        while pos <= input.len() {
            ticker.at(pos, cx)?;
            if regex.captures_read_at(&mut locations, input, pos).is_none() {
                break;
            }
            // Exactly one alternative, so one group, took part.
            let Some((kind, (start, end))) = self
                .kinds
                .iter()
                .enumerate()
                .find_map(|(i, kind)| locations.get(i + 1).map(|span| (*kind, span)))
            else {
                break;
            };
            let back = |n: usize| start.checked_sub(n).and_then(|i| input.get(i)).copied();
            let joined = match (kind, back(1)) {
                (_, None) => false,
                (Kind::V4, Some(b)) => b.is_ascii_digit(),
                (Kind::V6, Some(b':')) => back(2).is_some_and(|b| b.is_ascii_hexdigit()),
                (Kind::V6, Some(b)) => b.is_ascii_hexdigit(),
            };
            if joined {
                // Not an address start; the next one may begin inside it.
                pos = start.saturating_add(1);
                continue;
            }
            let ip = input.get(start..end).unwrap_or_default();
            if !(self.remove_local && is_local(ip)) {
                found(ip)?;
            }
            // An address is never empty; step anyway so the loop always ends.
            pos = end.max(pos.saturating_add(usize::from(end == start)));
        }
        Ok(())
    }
}

impl Operation for ExtractIps {
    fn id(&self) -> &str {
        SPEC.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        // CyberChef returns nothing at all here, not even the total line.
        let Some(regex) = &self.regex else {
            return Ok(Vec::new());
        };
        self.listing
            .collect(input, cx, |found| self.scan(regex, input, cx, found))
    }

    fn cost(&self, input_len: usize) -> Cost {
        let Some(regex) = &self.regex else {
            return Cost::linear(0);
        };
        // The shortest results: `::` and `0.0.0.0`.
        let min_result = if self.kinds.contains(&Kind::V6) { 2 } else { 7 };
        Cost {
            work: scan_work(regex.as_str().len(), 1, input_len)
                .saturating_add(self.listing.work(input_len)),
            memory: self.listing.memory(input_len, min_result),
        }
    }
}
