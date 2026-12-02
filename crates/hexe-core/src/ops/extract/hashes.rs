//! `extract-hashes`: text that could be a hash, by its length (CyberChef's
//! "Extract hashes").
//!
//! CyberChef's pattern is `(\b|^)[a-f0-9]{n}(\b|$)`: exactly `n` lower-case
//! hex digits that are a whole word (the neighbours are not letters, digits
//! or `_`). Upper-case hex is not found. The pattern has no look-around, so
//! it is the same here, with the ASCII word boundary JavaScript has; `^`
//! and `$` add nothing to `\b` beside a hex digit and are left out.
//!
//! With *All hashes* the lengths of 14 common digest sizes are searched one
//! after the other, and the results are listed in that order (all of the
//! shortest length first), each length in input order, as CyberChef does.

use regex::bytes::Regex;
use serde_json::Value;

use super::common::{compile, each_match, scan_work, with_total, Flags, DISPLAY_TOTAL};
use crate::ops::{
    ArgKind, ArgSpec, Args, ArgsError, Capped, Cost, OpCx, OpError, OpGroup, OpSpec, Operation,
};

/// The lengths searched by *All hashes*, in hex digits: CyberChef's list of
/// 4 to 1024 bits (MD5 is 32, SHA-1 40, SHA-224 56, SHA-256 64, SHA-384 96,
/// SHA-512 128).
pub(super) const ALL_LENGTHS: [usize; 14] = [1, 2, 4, 8, 16, 32, 40, 48, 56, 64, 80, 96, 128, 256];

/// Longest hash length accepted, in hex digits.
const MAX_LENGTH: i64 = 1024;

const ARGS: &[ArgSpec] = &[
    ArgSpec {
        key: "length",
        label: "Hash character length",
        help: "Hex digits: 32 MD5, 40 SHA-1, 64 SHA-256, 128 SHA-512",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Int {
            min: 1,
            max: MAX_LENGTH,
            default: 40,
        },
    },
    ArgSpec {
        key: "all_hashes",
        label: "All hashes",
        help: "Search 14 common lengths (1 to 256 digits) instead; listed by length",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bool { default: false },
    },
    DISPLAY_TOTAL,
];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "extract-hashes",
    title: "Extract hashes",
    group: OpGroup::Extract,
    help: "Lower-case hex words of a hash length, one per line",
    description: "Lists the words of exactly Hash character length lower-case hex digits (32 for MD5, 40 for SHA-1, 64 for SHA-256, 128 for SHA-512), which may be hashes. A word is bounded by anything but letters, digits and _; upper-case hex is not listed. All hashes searches 14 common lengths from 1 to 256 digits and lists the results length by length, so it also lists short hex words. The input is read as bytes and need not be UTF-8.",
    names: &["Extract hashes"],
    keywords: &["hash", "digest", "md5", "sha1", "sha256", "checksum", "ioc"],
    args: ARGS,
    build,
    summary: None,
};

/// A built `extract-hashes` step.
#[derive(Debug)]
struct ExtractHashes {
    /// One pattern per length, in output order.
    regexes: Vec<Regex>,
    display_total: bool,
}

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = Args::parse(ARGS, args)?;
    let lengths = if args.flag("all_hashes") {
        ALL_LENGTHS.to_vec()
    } else {
        vec![usize::try_from(args.int("length")).unwrap_or(1).max(1)]
    };
    // Bytes and the ASCII word boundary, as in JavaScript.
    let flags = Flags {
        unicode: false,
        ..Flags::BUILT_IN
    };
    let regexes = lengths
        .iter()
        .map(|n| compile(&format!(r"\b[a-f0-9]{{{n}}}\b"), flags, "length"))
        .collect::<Result<_, _>>()?;
    Ok(Box::new(ExtractHashes {
        regexes,
        display_total: args.flag("display_total"),
    }))
}

impl Operation for ExtractHashes {
    fn id(&self) -> &str {
        SPEC.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let mut out = Capped::new(cx.limit, input.len().min(4096));
        let mut count = 0usize;
        for regex in &self.regexes {
            each_match(regex, input, cx, |hash| {
                if count > 0 {
                    out.push_byte(b'\n')?;
                }
                count += 1;
                out.push(hash)
            })?;
        }
        if self.display_total {
            with_total("Total Results: ", count, out.into_inner(), cx.limit)
        } else {
            Ok(out.into_inner())
        }
    }

    fn cost(&self, input_len: usize) -> Cost {
        let work = self.regexes.iter().fold(0u64, |sum, regex| {
            sum.saturating_add(scan_work(regex.as_str().len(), 1, input_len))
        });
        Cost { work, memory: 0 }
    }
}
