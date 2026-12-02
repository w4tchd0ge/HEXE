//! `vigenere-encode` and `vigenere-decode`: the Vigenère cipher.
//!
//! A classical pen-and-paper cipher, written here from its definition and
//! CyberChef's description of its options: each ASCII letter is shifted by
//! the next letter of the key (a = 0 … z = 25) within its own case; every
//! other byte passes through and does not use up a key letter.

use std::fmt;

use serde_json::Value;

use super::{invalid, typed, CHECK_EVERY};
use crate::ops::{ArgKind, ArgSpec, ArgsError, OpCx, OpError, OpGroup, OpSpec, Operation};

/// The longest key, in letters.
const MAX_KEY: usize = 1024;

const ARGS: &[ArgSpec] = &[ArgSpec {
    key: "key",
    label: "Key",
    help: "Letters only, either case; it has no default",
    secret: true,
    required: true,
    random_len: None,
    kind: ArgKind::Text {
        max: MAX_KEY,
        default: "",
    },
}];

/// Registry entry for encoding.
pub(super) const ENCODE: OpSpec = OpSpec {
    id: "vigenere-encode",
    title: "Vigenère encode",
    group: OpGroup::Crypto,
    help: "Encode with the Vigenère cipher and a letter key",
    description: "Shifts each ASCII letter forward by the next letter of the key (a or A = 0 \
        … z or Z = 25), keeping its case: a polyalphabetic Caesar cipher. Every other byte, \
        including digits, punctuation, the bytes of non-ASCII characters and invalid UTF-8, \
        passes through unchanged and does not use up a key letter. The key is letters only.",
    names: &["Vigenère Encode"],
    keywords: &[
        "vigenere",
        "polyalphabetic",
        "classical",
        "caesar",
        "substitution",
    ],
    args: ARGS,
    build: build_encode,
    summary: None,
};

/// Registry entry for decoding.
pub(super) const DECODE: OpSpec = OpSpec {
    id: "vigenere-decode",
    title: "Vigenère decode",
    group: OpGroup::Crypto,
    help: "Decode the Vigenère cipher with its letter key",
    description: "Shifts each ASCII letter back by the next letter of the key (a or A = 0 … z \
        or Z = 25), keeping its case: the inverse of Vigenère encode. Every other byte, \
        including the bytes of non-ASCII characters and invalid UTF-8, passes through unchanged \
        and does not use up a key letter. The key is letters only.",
    names: &["Vigenère Decode"],
    keywords: &[
        "vigenere",
        "polyalphabetic",
        "classical",
        "caesar",
        "substitution",
    ],
    args: ARGS,
    build: build_decode,
    summary: None,
};

/// A built `vigenere-encode` or `vigenere-decode`.
struct Vigenere {
    /// The shift of each key letter, 0..26, already negated for decoding.
    shifts: Vec<u8>,
    decode: bool,
}

impl fmt::Debug for Vigenere {
    /// Never the key.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Vigenere")
            .field("decode", &self.decode)
            .finish_non_exhaustive()
    }
}

fn build_encode(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    build(args, false)
}

fn build_decode(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    build(args, true)
}

fn build(args: &Value, decode: bool) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(ARGS, args)?;
    let key = args.text("key");
    if key.is_empty() {
        return Err(invalid("key", "no key entered: give one of letters"));
    }
    if !key.bytes().all(|b| b.is_ascii_alphabetic()) {
        return Err(invalid("key", "the key must consist only of letters"));
    }
    let shifts = key
        .bytes()
        .map(|b| {
            let s = b.to_ascii_lowercase() - b'a';
            if decode {
                (26 - s) % 26
            } else {
                s
            }
        })
        .collect();
    Ok(Box::new(Vigenere { shifts, decode }))
}

impl Operation for Vigenere {
    fn id(&self) -> &str {
        if self.decode {
            DECODE.id
        } else {
            ENCODE.id
        }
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
        // The key never runs out: it is cycled, by letters of the input.
        let mut key = self.shifts.iter().copied().cycle();
        for chunk in input.chunks(CHECK_EVERY) {
            cx.check()?;
            for &b in chunk {
                let base = match b {
                    b'a'..=b'z' => b'a',
                    b'A'..=b'Z' => b'A',
                    _ => {
                        out.push(b);
                        continue;
                    }
                };
                let shift = key.next().unwrap_or(0);
                out.push(base + (b - base + shift) % 26);
            }
        }
        Ok(out)
    }
}
