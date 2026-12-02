//! `xor`: XOR the input with a repeating key, in one of four key schemes.
//!
//! The schemes and the null-preserving rule are CyberChef's (its `XOR`
//! operation), written here from their description.

use serde_json::Value;

use super::{typed, CHECK_EVERY};
use crate::ops::{
    ArgKind, ArgSpec, ArgsError, ByteFormat, Choice, OpCx, OpError, OpGroup, OpSpec, Operation,
};

/// Largest key, in bytes.
const MAX_KEY: usize = 4096;

/// How the key changes from byte to byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Scheme {
    /// The key repeats unchanged.
    Standard,
    /// A key byte becomes the input byte it was just used on.
    InputDifferential,
    /// A key byte becomes the output byte it just produced.
    OutputDifferential,
    /// The key for a byte is the next input byte (zero after the last).
    Cascade,
}

impl Scheme {
    /// The scheme named by a choice value of [`SCHEMES`].
    pub(super) fn from_choice(value: &str) -> Scheme {
        match value {
            "input_differential" => Scheme::InputDifferential,
            "output_differential" => Scheme::OutputDifferential,
            "cascade" => Scheme::Cascade,
            _ => Scheme::Standard,
        }
    }
}

/// The scheme choices `xor-brute-force` shares (it has no cascade).
pub(super) const SCHEMES: &[Choice] = &[
    Choice {
        value: "standard",
        label: "Standard",
    },
    Choice {
        value: "input_differential",
        label: "Input differential",
    },
    Choice {
        value: "output_differential",
        label: "Output differential",
    },
];

const ARGS: &[ArgSpec] = &[
    ArgSpec {
        key: "key",
        label: "Key",
        help: "Repeats over the input; an empty key leaves the input unchanged",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bytes {
            max: MAX_KEY,
            formats: &[
                ByteFormat::Hex,
                ByteFormat::Decimal,
                ByteFormat::Binary,
                ByteFormat::Base64,
                ByteFormat::Utf8,
                ByteFormat::Latin1,
            ],
            default_format: ByteFormat::Hex,
            default: "",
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
            choices: &[
                Choice {
                    value: "standard",
                    label: "Standard",
                },
                Choice {
                    value: "input_differential",
                    label: "Input differential",
                },
                Choice {
                    value: "output_differential",
                    label: "Output differential",
                },
                Choice {
                    value: "cascade",
                    label: "Cascade",
                },
            ],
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
];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "xor",
    title: "XOR",
    group: OpGroup::Crypto,
    help: "XOR the bytes with a repeating key",
    description: "XORs every input byte with the key, repeating the key over the input. \
        Schemes: standard (the key never changes), input differential (a key byte becomes the \
        input byte it was used on), output differential (it becomes the output byte it \
        produced), cascade (each byte is XORed with the next input byte, the last with zero). \
        Null preserving leaves a byte alone when it is zero or equal to its key byte, and such \
        a byte does not update a differential key. Works on bytes: the input need not be text.",
    names: &[],
    keywords: &["exclusive or", "bitwise", "obfuscation", "key"],
    args: ARGS,
    build,
    summary: None,
};

/// A built `xor`.
#[derive(Debug, Clone)]
struct Xor {
    key: Vec<u8>,
    scheme: Scheme,
    null_preserving: bool,
}

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(ARGS, args)?;
    Ok(Box::new(Xor {
        key: args.bytes("key").to_vec(),
        scheme: Scheme::from_choice(args.choice("scheme")),
        null_preserving: args.flag("null_preserving"),
    }))
}

/// XORs `input` with `key` under `scheme`, appending to `out`. `key` is the
/// working copy the differential schemes update; an empty key is one zero
/// byte. `check` is called every [`CHECK_EVERY`] bytes.
pub(super) fn xor_into(
    input: &[u8],
    key: &mut Vec<u8>,
    scheme: Scheme,
    null_preserving: bool,
    out: &mut Vec<u8>,
    check: &dyn Fn() -> Result<(), OpError>,
) -> Result<(), OpError> {
    if key.is_empty() {
        key.push(0);
    }
    let key_len = key.len();
    let mut slot = 0usize;
    for (i, &byte) in input.iter().enumerate() {
        if i % CHECK_EVERY == 0 {
            check()?;
        }
        let k = match scheme {
            Scheme::Cascade => input.get(i + 1).copied().unwrap_or(0),
            _ => key.get(slot).copied().unwrap_or(0),
        };
        let keep = null_preserving && (byte == 0 || byte == k);
        let x = if keep { byte } else { byte ^ k };
        out.push(x);
        if !keep {
            let next = match scheme {
                Scheme::InputDifferential => Some(byte),
                Scheme::OutputDifferential => Some(x),
                Scheme::Standard | Scheme::Cascade => None,
            };
            if let (Some(next), Some(cell)) = (next, key.get_mut(slot)) {
                *cell = next;
            }
        }
        slot += 1;
        if slot == key_len {
            slot = 0;
        }
    }
    Ok(())
}

impl Operation for Xor {
    fn id(&self) -> &str {
        SPEC.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        // The output is exactly as long as the input.
        if input.len() > cx.limit {
            return Err(OpError::OutputTooLarge { limit: cx.limit });
        }
        let mut out = Vec::with_capacity(input.len());
        let mut key = self.key.clone();
        xor_into(
            input,
            &mut key,
            self.scheme,
            self.null_preserving,
            &mut out,
            &|| cx.check(),
        )?;
        Ok(out)
    }
}
