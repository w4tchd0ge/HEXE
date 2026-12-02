//! `bacon-encode` and `bacon-decode`: Bacon's biliteral cipher, each letter
//! as five binary symbols.
//!
//! A classical pen-and-paper cipher, written here from its definition and
//! CyberChef's description of its options: the standard (24-letter, I = J
//! and U = V) or complete (26-letter) alphabet; the symbols written as 0/1 or
//! A/B, and read from 0/1, A/B, letter case, or the first letters of words
//! (A–M = 0, N–Z = 1). Only ASCII letters are letters.

use serde_json::Value;

use super::{typed, CHECK_EVERY};
use crate::ops::{
    ArgKind, ArgSpec, ArgsError, Capped, Choice, OpCx, OpError, OpGroup, OpSpec, Operation,
};

const ALPHABET: ArgSpec = ArgSpec {
    key: "alphabet",
    label: "Alphabet",
    help: "Standard: 24 letters, I = J and U = V; complete: 26",
    secret: false,
    required: false,
    random_len: None,
    kind: ArgKind::Choice {
        choices: &[
            Choice {
                value: "standard",
                label: "Standard (I=J and U=V)",
            },
            Choice {
                value: "complete",
                label: "Complete",
            },
        ],
        default: "standard",
    },
};

const INVERT: ArgSpec = ArgSpec {
    key: "invert",
    label: "Invert translation",
    help: "Swap the two symbols (0 ↔ 1, A ↔ B)",
    secret: false,
    required: false,
    random_len: None,
    kind: ArgKind::Bool { default: false },
};

const ENCODE_ARGS: &[ArgSpec] = &[
    ALPHABET,
    ArgSpec {
        key: "translation",
        label: "Translation",
        help: "The two symbols written",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice {
            choices: &[
                Choice {
                    value: "digits",
                    label: "0/1",
                },
                Choice {
                    value: "letters",
                    label: "A/B",
                },
            ],
            default: "digits",
        },
    },
    ArgSpec {
        key: "keep_extra",
        label: "Keep extra characters",
        help: "Keep what is not a letter in place, instead of groups of five",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bool { default: false },
    },
    INVERT,
];

const DECODE_ARGS: &[ArgSpec] = &[
    ALPHABET,
    ArgSpec {
        key: "translation",
        label: "Translation",
        help: "How the two symbols are read from the input",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice {
            choices: &[
                Choice {
                    value: "digits",
                    label: "0/1",
                },
                Choice {
                    value: "letters",
                    label: "A/B",
                },
                Choice {
                    value: "case",
                    label: "Case",
                },
                Choice {
                    value: "first_letter",
                    label: "A-M/N-Z first letter",
                },
            ],
            default: "digits",
        },
    },
    INVERT,
];

/// Registry entry for encoding.
pub(super) const ENCODE: OpSpec = OpSpec {
    id: "bacon-encode",
    title: "Bacon cipher encode",
    group: OpGroup::Crypto,
    help: "Encode letters as five 0/1 or A/B symbols each",
    description: "Bacon's biliteral cipher: each ASCII letter, either case, becomes its number \
        in the alphabet as five binary symbols, written 0/1 or A/B. The standard alphabet has \
        24 letters (I and J share a code, as do U and V); the complete one has 26. By default \
        everything else is dropped and the symbols are grouped in fives with spaces; with \
        `keep_extra` the other bytes stay in place (a 0 or 1 already in the text is then a \
        symbol too). `invert` swaps the symbols.",
    names: &["Bacon Cipher Encode"],
    keywords: &[
        "bacon",
        "baconian",
        "biliteral",
        "steganography",
        "classical",
    ],
    args: ENCODE_ARGS,
    build: build_encode,
    summary: None,
};

/// Registry entry for decoding.
pub(super) const DECODE: OpSpec = OpSpec {
    id: "bacon-decode",
    title: "Bacon cipher decode",
    group: OpGroup::Crypto,
    help: "Decode Bacon's cipher from 0/1, A/B, case or words",
    description: "Reads Bacon's biliteral cipher: the symbols come from the digits 0 and 1, \
        the letters A and B (either case), the case of every ASCII letter (upper = 1), or the \
        first letter of every word (A–M = 0, N–Z = 1, anything else by its code); other bytes \
        are ignored. Each group of five becomes an upper-case letter of the standard \
        (24-letter) or complete alphabet, a code past its end becomes `?`, and a last group \
        shorter than five is dropped. `invert` swaps the symbols first.",
    names: &["Bacon Cipher Decode"],
    keywords: &[
        "bacon",
        "baconian",
        "biliteral",
        "steganography",
        "classical",
    ],
    args: DECODE_ARGS,
    build: build_decode,
    summary: None,
};

/// The standard alphabet: I = J and U = V.
const STANDARD: &[u8; 24] = b"ABCDEFGHIKLMNOPQRSTUWXYZ";

/// The complete alphabet.
const COMPLETE: &[u8; 26] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ";

/// How decoding reads the symbols.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Read {
    Digits,
    Letters,
    Case,
    FirstLetter,
}

/// A built `bacon-encode`.
#[derive(Debug, Clone, Copy)]
struct Encode {
    standard: bool,
    letters: bool,
    keep: bool,
    invert: bool,
}

/// A built `bacon-decode`.
#[derive(Debug, Clone, Copy)]
struct Decode {
    standard: bool,
    read: Read,
    invert: bool,
}

fn build_encode(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(ENCODE_ARGS, args)?;
    Ok(Box::new(Encode {
        standard: args.choice("alphabet") == "standard",
        letters: args.choice("translation") == "letters",
        keep: args.flag("keep_extra"),
        invert: args.flag("invert"),
    }))
}

fn build_decode(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(DECODE_ARGS, args)?;
    let read = match args.choice("translation") {
        "letters" => Read::Letters,
        "case" => Read::Case,
        "first_letter" => Read::FirstLetter,
        _ => Read::Digits,
    };
    Ok(Box::new(Decode {
        standard: args.choice("alphabet") == "standard",
        read,
        invert: args.flag("invert"),
    }))
}

/// The five-bit code of the letter at `index` (0 for A … 25 for Z).
fn code(index: u8, standard: bool) -> u8 {
    if !standard {
        return index;
    }
    // I/J (8, 9) share 8, U/V (20, 21) share 19: J and later letters move
    // down one, V and later letters two.
    match index {
        0..=8 => index,
        9..=20 => index - 1,
        _ => index - 2,
    }
}

impl Encode {
    /// The symbol for bit `one`, after inversion and translation.
    fn symbol(&self, one: bool) -> u8 {
        match (one != self.invert, self.letters) {
            (false, false) => b'0',
            (true, false) => b'1',
            (false, true) => b'A',
            (true, true) => b'B',
        }
    }

    /// A 0 or 1 that was in the text, as encoding treats it: inverted and
    /// translated like a symbol (CyberChef works on the whole output text).
    fn stray(&self, b: u8) -> u8 {
        self.symbol(b == b'1')
    }
}

impl Operation for Encode {
    fn id(&self) -> &str {
        ENCODE.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let mut out = Capped::new(cx.limit, input.len().saturating_mul(6));
        // Without `keep_extra`: the symbols, grouped in fives.
        let mut in_group = 0;
        let mut push_symbol = |out: &mut Capped, s: u8| -> Result<(), OpError> {
            if in_group == 5 {
                out.push_byte(b' ')?;
                in_group = 0;
            }
            in_group += 1;
            out.push_byte(s)
        };
        let mut pending: Vec<u8> = Vec::with_capacity(5);
        for chunk in input.chunks(CHECK_EVERY) {
            cx.check()?;
            for &b in chunk {
                let symbols: Option<[u8; 5]> = if b.is_ascii_alphabetic() {
                    let c = code(b.to_ascii_uppercase() - b'A', self.standard);
                    Some([4, 3, 2, 1, 0].map(|shift| self.symbol(c >> shift & 1 == 1)))
                } else {
                    None
                };
                match (symbols, self.keep) {
                    (Some(five), true) => out.push(&five)?,
                    (None, true) if b == b'0' || b == b'1' => out.push_byte(self.stray(b))?,
                    (None, true) => out.push_byte(b)?,
                    // Grouping: a symbol is written once a group of five is
                    // whole, so a short last group is dropped.
                    (Some(five), false) => pending.extend_from_slice(&five),
                    (None, false) if b == b'0' || b == b'1' => pending.push(self.stray(b)),
                    (None, false) => {}
                }
                while pending.len() >= 5 {
                    for s in pending.drain(..5) {
                        push_symbol(&mut out, s)?;
                    }
                }
            }
        }
        Ok(out.into_inner())
    }
}

impl Decode {
    /// The bits the input stands for (before inversion), 0 or 1 each.
    fn bits(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let mut bits = Vec::with_capacity(input.len());
        if self.read == Read::FirstLetter {
            // The first byte of every run of non-whitespace: A–M (either
            // case) and anything below N is 0, the rest (N–Z, lower-case
            // letters of the rest of ASCII, non-ASCII) is 1, comparing its
            // upper-case form with N as CyberChef does.
            let mut at_start = true;
            for (i, &b) in input.iter().enumerate() {
                if i % CHECK_EVERY == 0 {
                    cx.check()?;
                }
                if b.is_ascii_whitespace() || b == 0x0B {
                    at_start = true;
                } else if at_start {
                    at_start = false;
                    bits.push(u8::from(b.to_ascii_uppercase() >= b'N'));
                }
            }
            return Ok(bits);
        }
        for chunk in input.chunks(CHECK_EVERY) {
            cx.check()?;
            bits.extend(chunk.iter().filter_map(|&b| match (self.read, b) {
                (Read::Digits, b'0' | b'1') => Some(b - b'0'),
                (Read::Letters, b'A' | b'a') => Some(0),
                (Read::Letters, b'B' | b'b') => Some(1),
                (Read::Case, b'A'..=b'Z') => Some(1),
                (Read::Case, b'a'..=b'z') => Some(0),
                _ => None,
            }));
        }
        Ok(bits)
    }
}

impl Operation for Decode {
    fn id(&self) -> &str {
        DECODE.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let bits = self.bits(input, cx)?;
        let alphabet: &[u8] = if self.standard { STANDARD } else { COMPLETE };
        let mut out = Capped::new(cx.limit, bits.len() / 5);
        for group in bits.as_chunks::<5>().0 {
            let n = group.iter().fold(0usize, |n, &bit| {
                n << 1 | usize::from(bit ^ u8::from(self.invert))
            });
            out.push_byte(alphabet.get(n).copied().unwrap_or(b'?'))?;
        }
        Ok(out.into_inner())
    }
}
