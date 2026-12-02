//! `xor-brute-force`: every XOR key of one or two bytes tried on a sample of
//! the input, one line per key, optionally filtered by a crib.
//!
//! The options and the line format are CyberChef's (`XOR Brute Force`),
//! written here from their description. The work is the key space times the
//! sample, which the operation declares as its cost.

use serde_json::Value;

use super::xor::{xor_into, Scheme, SCHEMES};
use super::{typed, CHECK_EVERY};
use crate::ops::{
    ArgKind, ArgSpec, ArgsError, ByteFormat, Capped, Cost, OpCx, OpError, OpGroup, OpSpec,
    Operation,
};

/// Largest sample, in bytes.
pub(super) const MAX_SAMPLE: i64 = 1024 * 1024;

/// Largest sample offset: the output cap, which no input exceeds.
const MAX_OFFSET: i64 = 64 * 1024 * 1024;

/// Largest crib, in bytes.
const MAX_CRIB: usize = 256;

const ARGS: &[ArgSpec] = &[
    ArgSpec {
        key: "key_length",
        label: "Key length",
        help: "Bytes in the key: 1 tries 255 keys, 2 tries 65,535",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Int {
            min: 1,
            max: 2,
            default: 1,
        },
    },
    ArgSpec {
        key: "sample_length",
        label: "Sample length",
        help: "How many input bytes every key is tried on",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Int {
            min: 0,
            max: MAX_SAMPLE,
            default: 100,
        },
    },
    ArgSpec {
        key: "sample_offset",
        label: "Sample offset",
        help: "Where in the input the sample starts",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Int {
            min: 0,
            max: MAX_OFFSET,
            default: 0,
        },
    },
    ArgSpec {
        key: "scheme",
        label: "Scheme",
        help: "How the key changes after each byte",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice {
            choices: SCHEMES,
            default: "standard",
        },
    },
    ArgSpec {
        key: "null_preserving",
        label: "Null preserving",
        help: "Leave a byte that is zero or equal to its key byte as it is",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bool { default: false },
    },
    ArgSpec {
        key: "print_key",
        label: "Print key",
        help: "Start every line with `Key = <hex>: `",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bool { default: true },
    },
    ArgSpec {
        key: "output_hex",
        label: "Output as hex",
        help: "Write each result as hex bytes separated by spaces",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bool { default: false },
    },
    ArgSpec {
        key: "crib",
        label: "Crib",
        help: "Known plaintext: only results containing it are kept (ASCII case ignored)",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bytes {
            max: MAX_CRIB,
            formats: &[
                ByteFormat::Utf8,
                ByteFormat::Hex,
                ByteFormat::Escaped,
                ByteFormat::Base64,
            ],
            default_format: ByteFormat::Utf8,
            default: "",
        },
    },
];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "xor-brute-force",
    title: "XOR brute force",
    group: OpGroup::Crypto,
    help: "Try every 1- or 2-byte XOR key on a sample",
    description: "Tries every XOR key of the given length except the all-zero key on a sample \
        of the input and writes one line per key: `Key = <hex>: ` (optional) and the result, as \
        the raw bytes with line feeds and carriage returns written `\\n` and `\\r`, or as hex \
        bytes separated by spaces. With a crib only the results that contain it are kept; the \
        comparison ignores ASCII case. The cost is the key space times the sample length, so a \
        long sample with a two-byte key is refused where recipes run once per payload. Works \
        on bytes: results that are not UTF-8 are written as they are.",
    names: &[],
    keywords: &["exclusive or", "bruteforce", "crack", "key", "crib"],
    args: ARGS,
    build,
    summary: None,
};

/// A built `xor-brute-force`.
#[derive(Debug, Clone)]
struct BruteForce {
    key_length: u8,
    sample_length: usize,
    sample_offset: usize,
    scheme: Scheme,
    null_preserving: bool,
    print_key: bool,
    output_hex: bool,
    /// Lower-cased (ASCII).
    crib: Vec<u8>,
}

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(ARGS, args)?;
    // The ranges are checked by the parser; a value out of them cannot get here.
    let size = |key: &str| usize::try_from(args.int(key)).unwrap_or(0);
    Ok(Box::new(BruteForce {
        key_length: if args.int("key_length") == 2 { 2 } else { 1 },
        sample_length: size("sample_length"),
        sample_offset: size("sample_offset"),
        scheme: Scheme::from_choice(args.choice("scheme")),
        null_preserving: args.flag("null_preserving"),
        print_key: args.flag("print_key"),
        output_hex: args.flag("output_hex"),
        crib: args.bytes("crib").to_ascii_lowercase(),
    }))
}

impl BruteForce {
    /// Keys tried: 256^length, the all-zero key included in the count.
    fn key_space(&self) -> u32 {
        if self.key_length == 2 {
            65_536
        } else {
            256
        }
    }
}

/// Whether `haystack` contains `needle` (both already lower-cased).
fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    memchr::memmem::find(haystack, needle).is_some()
}

impl Operation for BruteForce {
    fn class(&self) -> crate::ops::OpClass {
        crate::ops::OpClass::BruteForce
    }

    fn id(&self) -> &str {
        SPEC.id
    }

    /// The key space times the sample length the arguments ask for, whatever
    /// the input: the part a budget can refuse before any input exists.
    fn cost(&self, input_len: usize) -> Cost {
        let sample = u64::try_from(self.sample_length).unwrap_or(u64::MAX);
        let work = u64::from(self.key_space()).saturating_mul(sample) / 64;
        Cost {
            work: work.saturating_add(Cost::linear(input_len).work),
            memory: sample.saturating_mul(2),
        }
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let sample = input
            .get(self.sample_offset..)
            .map(|rest| rest.get(..self.sample_length).unwrap_or(rest))
            .unwrap_or_default();
        let mut out = Capped::new(cx.limit, 0);
        let mut result = Vec::with_capacity(sample.len());
        let mut lowered = Vec::new();
        let mut key = Vec::with_capacity(2);
        let mut since_check = 0usize;
        let mut first = true;
        for candidate in 1..self.key_space() {
            since_check = since_check.saturating_add(sample.len().max(1));
            if since_check >= CHECK_EVERY {
                since_check = 0;
                cx.check()?;
            }
            let [.., high, low] = candidate.to_be_bytes();
            key.clear();
            if self.key_length == 2 {
                key.push(high);
            }
            key.push(low);
            result.clear();
            xor_into(
                sample,
                &mut key,
                self.scheme,
                self.null_preserving,
                &mut result,
                &|| Ok(()),
            )?;
            if !self.crib.is_empty() {
                lowered.clear();
                lowered.extend(result.iter().map(u8::to_ascii_lowercase));
                if !contains(&lowered, &self.crib) {
                    continue;
                }
            }
            if !first {
                out.push_byte(b'\n')?;
            }
            first = false;
            if self.print_key {
                let label = if self.key_length == 2 {
                    format!("Key = {candidate:04x}: ")
                } else {
                    format!("Key = {candidate:02x}: ")
                };
                out.push(label.as_bytes())?;
            }
            if self.output_hex {
                // A table, not `format!` per byte: this loop can run up to
                // the 64 MiB output cap.
                const DIGITS: &[u8; 16] = b"0123456789abcdef";
                let mut text = Vec::with_capacity(result.len() * 3);
                for (i, b) in result.iter().enumerate() {
                    if i > 0 {
                        text.push(b' ');
                    }
                    text.push(DIGITS[usize::from(b >> 4)]);
                    text.push(DIGITS[usize::from(b & 0x0F)]);
                }
                out.push(&text)?;
            } else {
                let mut text = Vec::with_capacity(result.len());
                for &b in &result {
                    match b {
                        b'\n' => text.extend_from_slice(b"\\n"),
                        b'\r' => text.extend_from_slice(b"\\r"),
                        other => text.push(other),
                    }
                }
                out.push(&text)?;
            }
        }
        Ok(out.into_inner())
    }
}
